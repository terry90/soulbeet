#[cfg(feature = "server")]
use std::collections::HashMap;
#[cfg(feature = "server")]
use std::sync::{LazyLock, Once};
#[cfg(feature = "server")]
use std::time::Duration;

#[cfg(feature = "server")]
use crate::auth::UserId;
#[cfg(feature = "server")]
use shared::download::DownloadEvent;
#[cfg(feature = "server")]
use tokio::sync::{broadcast, RwLock};
#[cfg(feature = "server")]
use tracing::{info, warn};

/// Interval for cleaning up stale user channels (5 minutes).
#[cfg(feature = "server")]
const CHANNEL_CLEANUP_INTERVAL_SECS: u64 = 300;

/// Minimum idle time before a channel is considered stale (10 minutes).
#[cfg(feature = "server")]
const CHANNEL_STALE_THRESHOLD_SECS: u64 = 600;

/// A user's download event channel and the count of tasks using it, for cleanup
#[cfg(feature = "server")]
pub struct UserChannel {
    pub sender: broadcast::Sender<DownloadEvent>,
    pub active_tasks: std::sync::atomic::AtomicUsize,
    /// Timestamp of last activity (task registration or message send)
    last_activity: std::sync::atomic::AtomicU64,
}

#[cfg(feature = "server")]
impl UserChannel {
    pub fn new() -> Self {
        let (sender, _) = broadcast::channel(100);
        Self {
            sender,
            active_tasks: std::sync::atomic::AtomicUsize::new(0),
            last_activity: std::sync::atomic::AtomicU64::new(Self::current_timestamp()),
        }
    }

    fn current_timestamp() -> u64 {
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap_or_default()
            .as_secs()
    }

    /// Update the last activity timestamp
    pub fn touch(&self) {
        self.last_activity.store(
            Self::current_timestamp(),
            std::sync::atomic::Ordering::Relaxed,
        );
    }

    /// Check if the channel has been idle for longer than the threshold
    pub fn is_stale(&self) -> bool {
        let last = self
            .last_activity
            .load(std::sync::atomic::Ordering::Relaxed);
        let now = Self::current_timestamp();
        now.saturating_sub(last) > CHANNEL_STALE_THRESHOLD_SECS
    }

    /// Increment the active task count
    pub fn add_task(&self) {
        self.touch();
        self.active_tasks
            .fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    }

    /// Decrement the active task count (saturating at 0) and return true if no tasks remain
    pub fn remove_task(&self) -> bool {
        self.touch();
        let prev = self
            .active_tasks
            .fetch_update(
                std::sync::atomic::Ordering::AcqRel,
                std::sync::atomic::Ordering::Acquire,
                |cur| Some(cur.saturating_sub(1)),
            )
            .unwrap_or(0);
        prev <= 1
    }

    /// Get the current number of active tasks
    pub fn task_count(&self) -> usize {
        self.active_tasks.load(std::sync::atomic::Ordering::Relaxed)
    }
}

#[cfg(feature = "server")]
impl Default for UserChannel {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(feature = "server")]
pub static USER_CHANNELS: LazyLock<RwLock<HashMap<UserId, UserChannel>>> =
    LazyLock::new(|| RwLock::new(HashMap::new()));

#[cfg(feature = "server")]
pub static DISCOVERY_PROGRESS: LazyLock<
    RwLock<HashMap<String, shared::navidrome::DiscoveryProgress>>,
> = LazyLock::new(|| RwLock::new(HashMap::new()));

/// Shared server-wide graceful shutdown channel (flips from `false` to `true` on SIGINT/SIGTERM).
#[cfg(feature = "server")]
static SHUTDOWN_TX: LazyLock<tokio::sync::watch::Sender<bool>> =
    LazyLock::new(|| tokio::sync::watch::channel(false).0);

/// Returns a watch receiver that flips to `true` when graceful server shutdown begins.
#[cfg(feature = "server")]
pub fn shutdown_signal() -> tokio::sync::watch::Receiver<bool> {
    SHUTDOWN_TX.subscribe()
}

/// Signals all background daemon loops and workers to begin graceful shutdown.
#[cfg(feature = "server")]
pub fn trigger_shutdown() {
    let _ = SHUTDOWN_TX.send(true);
}

/// Awaits until `rx` observes `true` (or the sender is dropped).
#[cfg(feature = "server")]
pub async fn wait_for_shutdown(rx: &mut tokio::sync::watch::Receiver<bool>) {
    let _ = rx.wait_for(|&stopped| stopped).await;
}

/// Stops any in-process download backend engines started during this server's lifetime, bounded
/// so shutdown never hangs indefinitely.
#[cfg(feature = "server")]
pub async fn stop_active_backends() {
    let _ = tokio::time::timeout(Duration::from_secs(5), async {
        soulbeet::archive::ENGINE.stop().await;
        soulbeet::ytdlp::ENGINE.stop().await;
        soulbeet::gdstudio::ENGINE.stop().await;
    })
    .await;
}

#[cfg(feature = "server")]
fn panic_payload_message(payload: &(dyn std::any::Any + Send)) -> String {
    if let Some(s) = payload.downcast_ref::<&str>() {
        (*s).to_string()
    } else if let Some(s) = payload.downcast_ref::<String>() {
        s.clone()
    } else {
        "unknown panic payload".to_string()
    }
}

/// Runs `fut` inside `catch_unwind` so a panic in one scheduled tick logs a warning instead of
/// killing the daemon task.
#[cfg(feature = "server")]
async fn run_guarded<Fut>(task_name: &str, fut: Fut)
where
    Fut: std::future::Future<Output = ()>,
{
    if let Err(payload) =
        futures::FutureExt::catch_unwind(std::panic::AssertUnwindSafe(fut)).await
    {
        warn!(
            "Background task '{}' panicked (continuing on next interval): {}",
            task_name,
            panic_payload_message(payload.as_ref())
        );
    }
}

/// Sleeps for `dur` unless `shutdown` fires first. Returns `true` if the sleep completed
/// normally, or `false` if shutdown was triggered.
#[cfg(feature = "server")]
async fn sleep_or_shutdown(
    dur: Duration,
    shutdown: &mut tokio::sync::watch::Receiver<bool>,
) -> bool {
    if *shutdown.borrow() {
        return false;
    }
    tokio::select! {
        _ = wait_for_shutdown(shutdown) => false,
        _ = tokio::time::sleep(dur) => true,
    }
}

/// Minimum wait before retrying ASAP seasonal pack generation for a user whose previous attempt
/// yielded 0 tracks (guards against tight retry loops if upstream services or peers are dry).
#[cfg(feature = "server")]
const SEASONAL_RETRY_COOLDOWN: Duration = Duration::from_secs(30 * 60);

#[cfg(feature = "server")]
static SEASONAL_LAST_ATTEMPT: LazyLock<RwLock<HashMap<String, tokio::time::Instant>>> =
    LazyLock::new(|| RwLock::new(HashMap::new()));

#[cfg(feature = "server")]
fn seasonal_cooldown_elapsed(
    last_attempt: Option<tokio::time::Instant>,
    now: tokio::time::Instant,
) -> bool {
    match last_attempt {
        None => true,
        Some(ts) => now.saturating_duration_since(ts) >= SEASONAL_RETRY_COOLDOWN,
    }
}

/// Get or create a user channel, returning its sender
#[cfg(feature = "server")]
pub async fn get_or_create_user_channel(user: &UserId) -> broadcast::Sender<DownloadEvent> {
    let mut map = USER_CHANNELS.write().await;
    let channel = map.entry(user.clone()).or_insert_with(UserChannel::new);
    channel.sender.clone()
}

/// Sends to the user's channel as it is now: `cleanup_stale_channels` may
/// have replaced the one a long-running job saw at its start. Without a
/// channel nobody is listening, so none is created.
#[cfg(feature = "server")]
pub async fn send_user_event(user: &UserId, event: DownloadEvent) -> bool {
    let channels = USER_CHANNELS.read().await;
    let Some(channel) = channels.get(user) else {
        return false;
    };
    channel.touch();
    channel.sender.send(event).is_ok()
}

/// Sends `event` to `user`'s current channel without awaiting, falling back to spawning
/// `send_user_event` only if the channel map is momentarily write-locked. Returns `true` if a
/// live channel was found or delivery was scheduled.
#[cfg(feature = "server")]
pub fn send_user_event_now(user: &UserId, event: DownloadEvent) -> bool {
    match USER_CHANNELS.try_read() {
        Ok(channels) => match channels.get(user) {
            Some(channel) => {
                channel.touch();
                let _ = channel.sender.send(event);
                true
            }
            None => false,
        },
        Err(_) => {
            let user = user.clone();
            if let Ok(handle) = tokio::runtime::Handle::try_current() {
                handle.spawn(async move {
                    send_user_event(&user, event).await;
                });
                true
            } else {
                false
            }
        }
    }
}

/// Register a new task for a user
#[cfg(feature = "server")]
pub async fn register_user_task(user: &UserId) {
    let mut map = USER_CHANNELS.write().await;
    let channel = map.entry(user.clone()).or_insert_with(UserChannel::new);
    channel.add_task();
}

/// RAII guard that registers a user's background task synchronously before spawning and
/// unregisters it automatically when dropped (including on task panic or cancellation).
#[cfg(feature = "server")]
pub struct UserTaskGuard {
    user: UserId,
}

#[cfg(feature = "server")]
impl UserTaskGuard {
    pub async fn acquire(user: UserId) -> Self {
        register_user_task(&user).await;
        Self { user }
    }
}

#[cfg(feature = "server")]
impl Drop for UserTaskGuard {
    fn drop(&mut self) {
        if let Ok(map) = USER_CHANNELS.try_read() {
            if let Some(channel) = map.get(&self.user) {
                channel.remove_task();
            }
            return;
        }
        let user = self.user.clone();
        if let Ok(handle) = tokio::runtime::Handle::try_current() {
            handle.spawn(async move {
                unregister_user_task(&user).await;
            });
        }
    }
}

/// Unregister a task for a user and clean up if no tasks remain
#[cfg(feature = "server")]
pub async fn unregister_user_task(user: &UserId) {
    let should_cleanup = {
        let map = USER_CHANNELS.read().await;
        if let Some(channel) = map.get(user) {
            channel.remove_task()
        } else {
            false
        }
    };

    // If no more tasks and no receivers, we can clean up
    // Note: We keep the channel around for a bit in case new connections come in
    if should_cleanup {
        let map = USER_CHANNELS.read().await;
        if let Some(channel) = map.get(user) {
            if channel.sender.receiver_count() == 0 && channel.task_count() == 0 {
                info!(
                    "User {} has no active tasks or receivers, eligible for cleanup",
                    user
                );
                // We don't immediately remove to avoid race conditions
                // A background cleanup task could periodically clean stale channels
            }
        }
    }
}

/// Remove stale discovery progress entries (terminal > 30 min, stuck running > 1 hour)
#[cfg(feature = "server")]
pub async fn cleanup_stale_progress() {
    let mut map = DISCOVERY_PROGRESS.write().await;
    let stale: Vec<String> = map
        .iter()
        .filter(|(_, p)| {
            if !p.is_terminal() {
                if let Some(ref started) = p.started_at {
                    if let Ok(ts) = chrono::DateTime::parse_from_rfc3339(started) {
                        return chrono::Utc::now().signed_duration_since(ts).num_minutes() > 60;
                    }
                }
                return false;
            }
            if let Some(ref completed) = p.completed_at {
                if let Ok(ts) = chrono::DateTime::parse_from_rfc3339(completed) {
                    return chrono::Utc::now().signed_duration_since(ts).num_minutes() > 30;
                }
            }
            false
        })
        .map(|(k, _)| k.clone())
        .collect();
    for key in stale {
        map.remove(&key);
    }
}

/// Clean up stale user channels that have no active tasks or receivers
#[cfg(feature = "server")]
pub async fn cleanup_stale_channels() {
    let mut map = USER_CHANNELS.write().await;
    let stale_users: Vec<UserId> = map
        .iter()
        .filter(|(_, channel)| {
            let no_activity = channel.sender.receiver_count() == 0 && channel.task_count() == 0;
            no_activity && channel.is_stale()
        })
        .map(|(user, _)| user.clone())
        .collect();

    for user in stale_users {
        info!("Cleaning up stale channel for user: {}", user);
        map.remove(&user);
    }
}

/// Ensures the background cleanup task is started exactly once.
#[cfg(feature = "server")]
static CLEANUP_TASK_INIT: Once = Once::new();

/// Start the background task for cleaning up stale user channels.
#[cfg(feature = "server")]
pub fn start_channel_cleanup_task() {
    CLEANUP_TASK_INIT.call_once(|| {
        tokio::spawn(async {
            let mut shutdown = shutdown_signal();
            let mut interval =
                tokio::time::interval(Duration::from_secs(CHANNEL_CLEANUP_INTERVAL_SECS));
            loop {
                tokio::select! {
                    _ = wait_for_shutdown(&mut shutdown) => {
                        info!("Channel cleanup task exiting for shutdown");
                        break;
                    }
                    _ = interval.tick() => {}
                }
                run_guarded("channel_cleanup", async {
                    cleanup_stale_channels().await;
                    cleanup_stale_progress().await;
                    crate::core::connect::CONNECT_HUB
                        .prune_stale(CHANNEL_STALE_THRESHOLD_SECS as i64)
                        .await;
                })
                .await;
            }
        });
        info!(
            "Started user channel cleanup task (interval: {}s, stale threshold: {}s)",
            CHANNEL_CLEANUP_INTERVAL_SECS, CHANNEL_STALE_THRESHOLD_SECS
        );

        // Start the automation task (startup ASAP seasonal check, then sync ratings & discovery)
        tokio::spawn(async {
            let mut shutdown = shutdown_signal();
            // A promote or removal runs to its end once started, so a track can only be left
            // Promoting or Removing by a previous process.
            run_guarded("automation_startup_reset", async {
                match crate::models::discovery_playlist::DiscoveryTrackRow::reset_stale_claims_in(
                    &crate::db::DB,
                )
                .await
                {
                    Ok(0) => {}
                    Ok(n) => info!("Reset {n} tracks left Promoting or Removing by a previous run"),
                    Err(e) => warn!("Could not reset tracks left Promoting or Removing: {e}"),
                }
            })
            .await;
            // Wait 15s for DB and services to be ready, run the startup ASAP seasonal check
            // strictly sequenced before the 6h automation loop so GENERATION_LOCKS never collide
            // and rolling discovery is never starved.
            if !sleep_or_shutdown(Duration::from_secs(15), &mut shutdown).await {
                return;
            }
            run_guarded("seasonal_asap_check", run_seasonal_asap_check()).await;
            if !sleep_or_shutdown(Duration::from_secs(15), &mut shutdown).await {
                return;
            }
            repeat_spaced_with_shutdown(
                "automation",
                Duration::from_secs(6 * 3600),
                shutdown,
                run_automation,
            )
            .await;
        });
        info!("Started automation task (startup ASAP seasonal check in 15s, then 6h after each run ends)");

        tokio::spawn(async {
            let mut shutdown = shutdown_signal();
            let delay = first_recommendation_delay(&mut rand::rng());
            info!(
                "Recommendations start in {}s, then 6h after each cycle ends",
                delay.as_secs()
            );
            if !sleep_or_shutdown(delay, &mut shutdown).await {
                return;
            }
            repeat_spaced_with_shutdown(
                "recommendations",
                RECOMMENDATION_INTERVAL,
                shutdown,
                run_recommendations,
            )
            .await;
        });

        tokio::spawn(async {
            let mut shutdown = shutdown_signal();
            // Reset any archival upgrade jobs left in 'searching' by a previous process.
            run_guarded("archival_startup_reset", async {
                match crate::models::archival_upgrade::ArchivalUpgradeRow::reset_stale_searching_in(
                    &crate::db::DB,
                )
                .await
                {
                    Ok(0) => {}
                    Ok(n) => {
                        info!("Reset {n} archival upgrade jobs left searching by a previous run")
                    }
                    Err(e) => warn!("Could not reset archival upgrade jobs left searching: {e}"),
                }
            })
            .await;
            // Wait 45s after startup before running low-priority archival FLAC upgrades.
            if !sleep_or_shutdown(Duration::from_secs(45), &mut shutdown).await {
                return;
            }
            repeat_spaced_with_shutdown(
                "archival_worker",
                crate::core::archival::ARCHIVAL_WORKER_INTERVAL,
                shutdown,
                crate::core::archival::run_archival_worker_tick,
            )
            .await;
        });
        info!("Started low-priority archival FLAC upgrade worker");

        tokio::spawn(async {
            let mut shutdown = shutdown_signal();
            // Wait 30s after startup before starting the external Navidrome scan watcher.
            if !sleep_or_shutdown(Duration::from_secs(30), &mut shutdown).await {
                return;
            }
            let mut last_seen: HashMap<UserId, (chrono::DateTime<chrono::Utc>, i64)> =
                HashMap::new();
            let mut interval = tokio::time::interval(Duration::from_secs(SCAN_WATCHER_INTERVAL_SECS));
            interval.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
            loop {
                tokio::select! {
                    _ = wait_for_shutdown(&mut shutdown) => {
                        info!("External Navidrome scan watcher exiting for shutdown");
                        break;
                    }
                    _ = interval.tick() => {}
                }
                run_guarded("navidrome_scan_watcher", async {
                    poll_active_users_navidrome_scans(&mut last_seen).await;
                })
                .await;
            }
        });
        info!(
            "Started external Navidrome scan watcher (interval: {}s, active WS users only)",
            SCAN_WATCHER_INTERVAL_SECS
        );
    });
}

#[cfg(feature = "server")]
const SCAN_WATCHER_INTERVAL_SECS: u64 = 60;

/// Evaluates whether a settled Navidrome scan status differs from the user's last recorded
/// baseline `(last_scan, count)`. Returns `Some(true)` when an external scan completed with new
/// state, `Some(false)` when establishing an initial baseline (no notification), or `None` while
/// a scan is still running.
#[cfg(feature = "server")]
fn classify_scan_status(
    prev: Option<(chrono::DateTime<chrono::Utc>, i64)>,
    status: &soulbeet::navidrome::ScanStatus,
) -> Option<((chrono::DateTime<chrono::Utc>, i64), bool)> {
    if status.scanning {
        return None;
    }
    let current = (status.last_scan, status.count);
    match prev {
        None => Some((current, false)),
        Some(old) => Some((current, old != current)),
    }
}

/// Polls Navidrome `getScanStatus` ONLY for users that currently have at least one active
/// WebSocket subscriber in `USER_CHANNELS`, broadcasting `Library` + `Mixes` invalidations
/// whenever an external scan finishes with a new `(last_scan, count)`.
#[cfg(feature = "server")]
async fn poll_active_users_navidrome_scans(
    last_seen: &mut HashMap<UserId, (chrono::DateTime<chrono::Utc>, i64)>,
) {
    let active_users: Vec<UserId> = {
        let channels = USER_CHANNELS.read().await;
        channels
            .iter()
            .filter(|(_, ch)| ch.sender.receiver_count() > 0)
            .map(|(uid, _)| uid.clone())
            .collect()
    };

    last_seen.retain(|uid, _| active_users.contains(uid));

    for user in active_users {
        let Ok(navi) = crate::services::navidrome_client_for_user(user.as_str()).await else {
            continue;
        };
        let Ok(status) = navi.get_scan_status().await else {
            continue;
        };
        let prev = last_seen.get(&user).copied();
        if let Some((next, changed)) = classify_scan_status(prev, &status) {
            last_seen.insert(user.clone(), next);
            if changed {
                info!(
                    "External Navidrome scan detected for user {} (count={}); notifying connected clients",
                    user, status.count
                );
                crate::events::notify_user(
                    &user,
                    &[
                        shared::events::StateDomain::Library,
                        shared::events::StateDomain::Mixes,
                    ],
                    None,
                    None,
                );
            }
        }
    }
}

/// Runs `cycle` repeatedly until `shutdown` fires, waiting `period` after each cycle ends and
/// catching any panic inside an iteration so the loop survives to the next interval.
#[cfg(feature = "server")]
async fn repeat_spaced_with_shutdown<F, Fut>(
    task_name: &str,
    period: Duration,
    mut shutdown: tokio::sync::watch::Receiver<bool>,
    mut cycle: F,
) where
    F: FnMut() -> Fut,
    Fut: std::future::Future<Output = ()>,
{
    loop {
        if *shutdown.borrow() {
            break;
        }
        run_guarded(task_name, cycle()).await;
        tokio::select! {
            _ = wait_for_shutdown(&mut shutdown) => break,
            _ = tokio::time::sleep(period) => {}
        }
    }
}

/// Runs `cycle` until server shutdown and waits `period` after each one ends. A tokio interval,
/// even with MissedTickBehavior::Delay, starts the next cycle at once after one that ran past
/// the period, and these cycles call remote services that may be the reason it ran long.
#[cfg(feature = "server")]
#[allow(dead_code)]
async fn repeat_spaced<F, Fut>(period: Duration, cycle: F)
where
    F: FnMut() -> Fut,
    Fut: std::future::Future<Output = ()>,
{
    repeat_spaced_with_shutdown("scheduled_cycle", period, shutdown_signal(), cycle).await;
}

#[cfg(feature = "server")]
const RECOMMENDATION_INTERVAL: Duration = Duration::from_secs(6 * 3600);

/// 30 s for the server to be ready, then a random point in the first cycle, so installs
/// started together do not call ListenBrainz and Deezer in step.
#[cfg(feature = "server")]
fn first_recommendation_delay(rng: &mut impl rand::Rng) -> Duration {
    Duration::from_secs(30 + rng.random_range(0..RECOMMENDATION_INTERVAL.as_secs()))
}

/// One recommendation cycle: drops expired music facts, then, for each user with discovery
/// on, builds their profile once and stores their selected profiles' candidates from it.
#[cfg(feature = "server")]
async fn run_recommendations() {
    use crate::core::index::ServerNavidrome;
    use crate::core::recommend::{
        automatic_discovery_ready, due_in, generate_in, DiscoveryServices, DiscoveryStart,
    };
    use crate::db::DB;

    match crate::models::knowledge_cache::prune_expired_in(&DB).await {
        Ok(n) => info!("Recommendations: pruned {n} expired cached facts"),
        Err(e) => warn!("Recommendations: could not prune expired cached facts: {e}"),
    }
    if let Err(e) = crate::server_fns::client::discovery_play::prune_receipts(&DB).await {
        warn!("Could not prune expired preview receipts: {e}");
    }
    let due = match due_in(&DB).await {
        Ok(due) => due,
        Err(e) => {
            warn!("Recommendations: failed to get the users with discovery on: {e}");
            return;
        }
    };
    let services = DiscoveryServices::live();
    for (user, profiles) in &due {
        let id = UserId::new(&user.id);
        if !automatic_discovery_ready(&user.id, DiscoveryStart::Automatic).await {
            continue;
        }
        match generate_in(&DB, &ServerNavidrome, &services, &id, profiles).await {
            Ok(count) => {
                info!(
                    "Recommendations: generated {} candidates for user {}",
                    count, user.username
                );
                crate::events::notify_user(
                    &id,
                    &[
                        shared::events::StateDomain::Discovery,
                        shared::events::StateDomain::Mixes,
                    ],
                    None,
                    None,
                );
            }
            Err(f) => warn!(
                "Recommendations: generation failed for {}: {}",
                user.username,
                crate::core::logged(&f)
            ),
        }
    }
}

/// Returns true when a calendar-active seasonal mix has fewer staged pending tracks than its
/// configured `target_tracks` and therefore needs initial generation or top-up.
#[cfg(feature = "server")]
pub(crate) fn seasonal_pack_needs_fill(pending_count: usize, target_tracks: u32) -> bool {
    pending_count < target_tracks as usize
}

/// Runs once shortly after startup: for every user with discovery enabled, a discovery folder,
/// and a configured download backend, checks whether any calendar-active seasonal mix has fewer
/// pending staged tracks than `target_tracks` and kicks off seasonal pack generation ASAP
/// (guarded by the per-user generation lock and an in-memory retry cooldown).
#[cfg(feature = "server")]
async fn run_seasonal_asap_check() {
    use crate::models::discovery_playlist::DiscoveryTrackRow;
    use crate::models::folder::Folder;
    use crate::models::user::User;
    use crate::models::user_settings::UserSettings;
    use shared::failure::FailureCode;

    if crate::services::download_backend(None).await.is_err() {
        info!("Seasonal ASAP check: no download backend configured, skipping");
        return;
    }
    if let Some(failure) = crate::importer_health::blocking_failure().await {
        warn!(
            "Seasonal ASAP check: importer unavailable ({}), skipping",
            failure.message
        );
        return;
    }

    let connected_users = match User::get_connected_users().await {
        Ok(users) => users,
        Err(e) => {
            warn!("Seasonal ASAP check: failed to list connected users: {}", e);
            return;
        }
    };

    let now_utc = chrono::Utc::now();
    for user in connected_users {
        // The first rolling run checks seasonal packs too, using the same rating sync.
        if !UserSettings::get(&user.id).await.is_ok_and(|s| {
            s.discovery_enabled
                && s.discovery_seasonal_enabled
                && s.discovery_last_generated_at.is_some()
        }) {
            continue;
        }
        let Ok(Some(folder)) = Folder::get_for_user(&user.id).await else {
            continue;
        };
        let folder_id = folder.id.as_str();

        let now_inst = tokio::time::Instant::now();
        {
            let attempts = SEASONAL_LAST_ATTEMPT.read().await;
            if !seasonal_cooldown_elapsed(attempts.get(&user.id).copied(), now_inst) {
                continue;
            }
        }

        let Ok((_, active_seasonal)) =
            crate::core::contextual::list_calendar_active_seasonal_defs_in(
                &crate::db::DB,
                &user.id,
                now_utc,
            )
            .await
        else {
            continue;
        };

        let mut underfilled_slugs = Vec::new();
        for (def, _) in &active_seasonal {
            let count = DiscoveryTrackRow::get_pending_by_folder_and_pack_in(
                &crate::db::DB,
                folder_id,
                &def.slug,
            )
            .await
            .map(|v| v.len())
            .unwrap_or(0);
            if seasonal_pack_needs_fill(count, def.target_tracks) {
                underfilled_slugs.push(def.slug.as_str());
            }
        }
        if underfilled_slugs.is_empty() {
            continue;
        }

        {
            let mut attempts = SEASONAL_LAST_ATTEMPT.write().await;
            attempts.insert(user.id.clone(), now_inst);
        }

        info!(
            "Seasonal ASAP check: building/refilling active seasonal mix(es) [{}] for user {}",
            underfilled_slugs.join(", "),
            user.username
        );
        match crate::server_fns::discovery::generate_seasonal_packs_for_user(&user.id).await {
            Ok(imported) => {
                info!(
                    "Seasonal ASAP check: imported {} seasonal tracks for user {}",
                    imported, user.username
                );
            }
            Err(f) if f.code == FailureCode::AlreadyRunning => {
                info!(
                    "Seasonal ASAP check: discovery already running for user {}, skipping",
                    user.username
                );
            }
            Err(f) => {
                warn!(
                    "Seasonal ASAP check: seasonal generation failed for {}: {}",
                    user.username,
                    crate::core::logged(&f)
                );
            }
        }
    }
}

#[cfg(feature = "server")]
async fn run_automation() {
    use crate::core::ratings::AutoDeletePermit;
    use crate::models::user::User;

    // Run automation for each connected user
    let connected_users = match User::get_connected_users().await {
        Ok(users) => users,
        Err(e) => {
            info!("Automation: failed to get connected users: {}", e);
            return;
        }
    };

    if connected_users.is_empty() {
        info!("Automation: no connected Navidrome users, skipping");
        return;
    }

    // 1. Sync ratings for each connected user. Expiry deletes only what this cycle's sync of the
    // user found not rated to keep, so a user whose sync failed has no entry and nothing expires.
    let mut synced = HashMap::new();
    for user in &connected_users {
        info!("Automation: syncing ratings for user {}...", user.username);
        let ctx = crate::auth::UserCtx {
            user_id: user.id.clone(),
            username: user.username.clone(),
            role: user.role,
        };
        match crate::core::ratings::sync(&ctx, AutoDeletePermit::Allowed).await {
            Ok(report) => {
                let result = report.counts();
                info!(
                    "Automation: sync complete for {} - {} scanned, {} deletions, {} promoted, {} removed, {} kept",
                    user.username, result.total_songs_scanned, result.deleted_tracks,
                    result.promoted_tracks, result.removed_tracks, result.kept_tracks
                );
                synced.insert(
                    user.id.clone(),
                    (report.expirable, report.has_discovery_seed),
                );
            }
            Err(f) => info!(
                "Automation: sync failed for {}: {}",
                user.username,
                crate::core::logged(&f)
            ),
        }
    }

    // 2. Create/update discovery playlists (after scan has indexed new files)
    for user in &connected_users {
        match crate::server_fns::discovery::reconcile_discovery_playlists(&user.id).await {
            Ok(()) => {}
            Err(e) => info!(
                "Automation: playlist reconciliation failed for {}: {}",
                user.username, e
            ),
        }
    }

    // 3. Expire old discovery tracks per-profile and refill gaps
    for user in &connected_users {
        let user_id = &user.id;
        let settings = match crate::models::user_settings::UserSettings::get(user_id).await {
            Ok(s) if s.discovery_enabled => s,
            _ => continue,
        };
        let lifetime_map = settings.parse_lifetime_days();
        let now = chrono::Utc::now();
        let folder = match crate::models::folder::Folder::get_for_user(user_id).await {
            Ok(Some(folder)) => Some(folder),
            Ok(None) => None,
            Err(e) => {
                warn!(
                    "Automation: library folder of user {} cannot be read, so no track expires: {e}",
                    user.username
                );
                None
            }
        };

        match (&folder, synced.get(&user.id)) {
            (None, _) => {}
            (Some(_), None) => info!(
                "Automation: the rating sync of user {} failed, so no track expires",
                user.username
            ),
            (Some(folder), Some((expirable, _))) => {
                let guard = crate::core::delete_guard::Guard::live();
                let expired = crate::core::discovery::expire_checked_in(
                    &crate::db::DB,
                    &crate::import_queue::IMPORT_QUEUE,
                    folder,
                    &lifetime_map,
                    now,
                    expirable,
                    settings.external_rating_sync_enabled.then_some((
                        &guard,
                        settings.discovery_promote_threshold,
                    )),
                )
                .await;
                match expired {
                    Ok(0) => {}
                    Ok(n) => info!("Automation: expired {n} tracks for user {}", user.username),
                    Err(e) => {
                        warn!(
                            "Automation: pending tracks of user {} cannot be read, so no track expires: {e}",
                            user.username
                        );
                        continue;
                    }
                }
            }
        }

        let Some(ref folder) = folder else {
            continue;
        };

        // Check cheaply whether any enabled rolling profile or active seasonal pack needs tracks
        // before claiming DISCOVERY_PROGRESS so idle cycles stay silent.
        let selected_profiles = crate::core::discovery::parse_profiles(&settings.discovery_profiles);
        let track_counts = settings.parse_track_counts();
        let mut initial_profiles = Vec::with_capacity(selected_profiles.len());
        let mut needs_rolling = false;
        for profile in &selected_profiles {
            let profile_name = profile.name();
            let target = track_counts.get(profile_name).copied().unwrap_or(10) as usize;
            let existing =
                crate::models::discovery_playlist::DiscoveryTrackRow::get_pending_by_folder_and_profile_in(
                    &crate::db::DB,
                    &folder.id,
                    profile_name,
                )
                .await
                .map(|v| v.len())
                .unwrap_or(0);
            let phase = if target.saturating_sub(existing) == 0 {
                shared::navidrome::ProfilePhase::Skipped
            } else {
                needs_rolling = true;
                shared::navidrome::ProfilePhase::Waiting
            };
            initial_profiles.push(shared::navidrome::ProfileProgress {
                profile: profile_name.to_string(),
                phase,
                current: 0,
                total: 0,
            });
        }

        let mut needs_seasonal = false;
        if !needs_rolling && settings.discovery_seasonal_enabled {
            if let Ok((_, active_seasonal)) =
                crate::core::contextual::list_calendar_active_seasonal_defs_in(
                    &crate::db::DB,
                    user_id,
                    now,
                )
                .await
            {
                for (def, _) in &active_seasonal {
                    let count =
                        crate::models::discovery_playlist::DiscoveryTrackRow::get_pending_by_folder_and_pack_in(
                            &crate::db::DB,
                            &folder.id,
                            &def.slug,
                        )
                        .await
                        .map(|v| v.len())
                        .unwrap_or(0);
                    if seasonal_pack_needs_fill(count, def.target_tracks) {
                        needs_seasonal = true;
                        break;
                    }
                }
            }
        }

        if !needs_rolling && !needs_seasonal {
            continue;
        }

        let Some((_, has_seed)) = synced.get(user_id) else {
            continue;
        };
        if !crate::core::recommend::automatic_discovery_ready(
            user_id,
            crate::core::recommend::DiscoveryStart::AfterRatingSync(*has_seed),
        )
        .await
        {
            continue;
        }

        let progress = shared::navidrome::DiscoveryProgress {
            status: shared::navidrome::GenerationStatus::Running,
            profiles: initial_profiles,
            started_at: Some(chrono::Utc::now().to_rfc3339()),
            ..Default::default()
        };
        let claimed = {
            let mut map = DISCOVERY_PROGRESS.write().await;
            crate::core::discovery::claim_run(&mut map, user_id, progress.clone()).is_ok()
        };
        if !claimed {
            info!(
                "Automation: discovery already running for {}, skipping refill",
                user.username
            );
            continue;
        }
        let u = UserId::new(user_id);
        crate::events::broadcast_discovery_progress(&u, progress);
        crate::events::notify_user(
            &u,
            &[
                shared::events::StateDomain::Discovery,
                shared::events::StateDomain::Mixes,
            ],
            None,
            None,
        );

        // Refill any gaps (generate_discovery_playlist_internal accounts for existing tracks)
        let outcome = futures::FutureExt::catch_unwind(std::panic::AssertUnwindSafe(
            crate::server_fns::discovery::generate_discovery_playlist_internal(user_id),
        ))
        .await;
        match &outcome {
            Ok(Ok(result)) if result.total_imported > 0 => {
                info!(
                    "Automation: refilled {} tracks for user {}",
                    result.total_imported, user.username
                );
            }
            Ok(Ok(_)) => {}
            Ok(Err(e)) => info!(
                "Automation: refill failed for {}: {}",
                user.username, e.message
            ),
            Err(_) => warn!(
                "Automation: discovery refill panicked for user {}",
                user.username
            ),
        }
        let (finalized, queued) =
            crate::server_fns::discovery::finalize_progress_and_drain(user_id, outcome).await;
        crate::server_fns::discovery::broadcast_finalized_progress(user_id, finalized);
        if !queued.is_empty() {
            crate::server_fns::discovery::start_targeted_rolling_generation(user_id, queued).await;
        }
    }
}

#[cfg(all(test, feature = "server"))]
mod tests {
    use super::*;

    #[test]
    fn the_recommendation_cycle_starts_within_six_hours_of_boot() {
        let mut rng = rand::rng();
        for _ in 0..1000 {
            let d = first_recommendation_delay(&mut rng);
            assert!(d >= Duration::from_secs(30) && d < Duration::from_secs(30 + 21_600));
        }
    }

    #[tokio::test(start_paused = true)]
    async fn a_cycle_that_runs_past_the_period_is_followed_by_a_full_period() {
        use std::sync::{Arc, Mutex};
        use tokio::time::Instant;

        let hour = Duration::from_secs(3600);
        let boot = Instant::now();
        let starts = Arc::new(Mutex::new(Vec::new()));
        let seen = starts.clone();
        let task = tokio::spawn(repeat_spaced(6 * hour, move || {
            let seen = seen.clone();
            async move {
                let first = {
                    let mut seen = seen.lock().unwrap();
                    seen.push(boot.elapsed());
                    seen.len() == 1
                };
                tokio::time::sleep(if first { 7 * hour } else { hour }).await;
            }
        }));

        tokio::time::sleep(21 * hour).await;
        task.abort();
        assert_eq!(
            *starts.lock().unwrap(),
            vec![Duration::ZERO, 13 * hour, 20 * hour]
        );
    }

    #[test]
    fn seasonal_asap_retry_cooldown_blocks_tight_loops() {
        let now = tokio::time::Instant::now();
        assert!(seasonal_cooldown_elapsed(None, now));
        assert!(!seasonal_cooldown_elapsed(Some(now), now));
        assert!(!seasonal_cooldown_elapsed(
            Some(now),
            now + Duration::from_secs(60)
        ));
        assert!(seasonal_cooldown_elapsed(
            Some(now),
            now + SEASONAL_RETRY_COOLDOWN
        ));
    }

    #[test]
    fn seasonal_asap_check_detects_empty_and_partially_filled_packs() {
        assert!(seasonal_pack_needs_fill(0, 25));
        assert!(seasonal_pack_needs_fill(1, 25));
        assert!(seasonal_pack_needs_fill(24, 25));
        assert!(!seasonal_pack_needs_fill(25, 25));
        assert!(!seasonal_pack_needs_fill(30, 25));
    }

    #[test]
    fn external_scan_watcher_establishes_baseline_skips_in_progress_and_detects_changes() {
        use chrono::TimeZone;

        let t1 = chrono::Utc.with_ymd_and_hms(2026, 12, 7, 10, 0, 0).unwrap();
        let t2 = chrono::Utc.with_ymd_and_hms(2026, 12, 7, 10, 5, 0).unwrap();

        let scanning = soulbeet::navidrome::ScanStatus {
            scanning: true,
            count: 100,
            last_scan: t1,
            error: String::new(),
            elapsed_time: 5,
        };
        assert_eq!(classify_scan_status(None, &scanning), None);

        let settled1 = soulbeet::navidrome::ScanStatus {
            scanning: false,
            count: 100,
            last_scan: t1,
            error: String::new(),
            elapsed_time: 10,
        };
        // First observation establishes baseline without firing a notification.
        assert_eq!(classify_scan_status(None, &settled1), Some(((t1, 100), false)));
        // Identical observation does not notify.
        assert_eq!(
            classify_scan_status(Some((t1, 100)), &settled1),
            Some(((t1, 100), false))
        );

        let settled2 = soulbeet::navidrome::ScanStatus {
            scanning: false,
            count: 105,
            last_scan: t2,
            error: String::new(),
            elapsed_time: 8,
        };
        // New (last_scan, count) fires a notification.
        assert_eq!(
            classify_scan_status(Some((t1, 100)), &settled2),
            Some(((t2, 105), true))
        );
    }

    #[tokio::test(start_paused = true)]
    async fn repeat_spaced_recovers_from_panic_and_exits_on_shutdown() {
        use std::sync::atomic::{AtomicUsize, Ordering};
        use std::sync::Arc;

        let (tx, rx) = tokio::sync::watch::channel(false);
        let calls = Arc::new(AtomicUsize::new(0));
        let calls_clone = Arc::clone(&calls);

        let task = tokio::spawn(repeat_spaced_with_shutdown(
            "test_panic_loop",
            Duration::from_secs(10),
            rx,
            move || {
                let calls = Arc::clone(&calls_clone);
                async move {
                    let n = calls.fetch_add(1, Ordering::SeqCst);
                    if n == 0 {
                        panic!("simulated transient panic");
                    }
                }
            },
        ));

        // Let the first (panicking) tick and the second (recovered) tick execute.
        tokio::time::sleep(Duration::from_secs(15)).await;
        assert_eq!(calls.load(Ordering::SeqCst), 2);

        // Trigger shutdown while sleeping between ticks and verify clean exit.
        let _ = tx.send(true);
        tokio::time::timeout(Duration::from_secs(1), task)
            .await
            .expect("loop should exit promptly on shutdown")
            .expect("loop task must not propagate inner panic");
        assert_eq!(calls.load(Ordering::SeqCst), 2);
    }
}
