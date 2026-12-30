use dioxus::prelude::*;
use shared::navidrome::{DiscoveryConfig, DiscoveryTrack};

#[cfg(feature = "server")]
use dioxus::logger::tracing::{debug, info, warn};

#[cfg(feature = "server")]
use std::collections::HashMap;
#[cfg(feature = "server")]
use std::sync::{Arc, LazyLock};
#[cfg(feature = "server")]
use tokio::sync::Mutex;

#[cfg(feature = "server")]
static GENERATION_LOCKS: LazyLock<Mutex<HashMap<String, Arc<Mutex<()>>>>> =
    LazyLock::new(|| Mutex::new(HashMap::new()));

#[cfg(feature = "server")]
static PENDING_GENERATION_PROFILES: LazyLock<
    std::sync::Mutex<HashMap<String, Vec<shared::recommendation::DiscoveryProfile>>>,
> = LazyLock::new(|| std::sync::Mutex::new(HashMap::new()));

#[cfg(feature = "server")]
pub(crate) fn pending_generation_profiles_for(
    user_id: &str,
) -> Vec<shared::recommendation::DiscoveryProfile> {
    PENDING_GENERATION_PROFILES
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .get(user_id)
        .cloned()
        .unwrap_or_default()
}

#[cfg(feature = "server")]
pub(crate) fn queue_pending_generation_profiles(
    user_id: &str,
    profiles: Vec<shared::recommendation::DiscoveryProfile>,
) {
    if profiles.is_empty() {
        return;
    }
    let mut map = PENDING_GENERATION_PROFILES
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let entry = map.entry(user_id.to_string()).or_default();
    for profile in profiles {
        if !entry.contains(&profile) {
            entry.push(profile);
        }
    }
}

#[cfg(feature = "server")]
pub(crate) fn drain_pending_generation_profiles(
    user_id: &str,
) -> Vec<shared::recommendation::DiscoveryProfile> {
    PENDING_GENERATION_PROFILES
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .remove(user_id)
        .unwrap_or_default()
}

#[cfg(feature = "server")]
pub(crate) fn prune_pending_generation_profiles(
    user_id: &str,
    discovery_enabled: bool,
    enabled_profiles: &[shared::recommendation::DiscoveryProfile],
) {
    let mut map = PENDING_GENERATION_PROFILES
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    if !discovery_enabled {
        map.remove(user_id);
        return;
    }
    if let Some(entry) = map.get_mut(user_id) {
        entry.retain(|p| enabled_profiles.contains(p));
        if entry.is_empty() {
            map.remove(user_id);
        }
    }
}

#[cfg(feature = "server")]
async fn filter_live_enabled_profiles_in(
    db: &sqlx::SqlitePool,
    user_id: &str,
    profiles: Vec<shared::recommendation::DiscoveryProfile>,
) -> Vec<shared::recommendation::DiscoveryProfile> {
    if profiles.is_empty() {
        return Vec::new();
    }
    let settings = match UserSettings::get_in(db, user_id).await {
        Ok(settings) => settings,
        Err(e) => {
            warn!(
                "Could not verify live discovery settings for user {} before targeted generation: {}",
                user_id, e
            );
            return Vec::new();
        }
    };
    if !settings.discovery_enabled {
        return Vec::new();
    }
    let enabled = parse_profiles(&settings.discovery_profiles);
    let mut filtered = Vec::new();
    for profile in profiles {
        if enabled.contains(&profile) && !filtered.contains(&profile) {
            filtered.push(profile);
        }
    }
    filtered
}

#[cfg(feature = "server")]
fn build_initial_progress_for_profiles(
    profiles: &[shared::recommendation::DiscoveryProfile],
) -> shared::navidrome::DiscoveryProgress {
    shared::navidrome::DiscoveryProgress {
        status: shared::navidrome::GenerationStatus::Running,
        profiles: profiles
            .iter()
            .map(|p| shared::navidrome::ProfileProgress {
                profile: p.name().to_string(),
                phase: shared::navidrome::ProfilePhase::Waiting,
                current: 0,
                total: 0,
            })
            .collect(),
        started_at: Some(chrono::Utc::now().to_rfc3339()),
        ..Default::default()
    }
}

#[cfg(feature = "server")]
pub(crate) enum FinalizedRun {
    Complete(Option<shared::navidrome::DiscoveryProgress>),
    Error(Option<shared::navidrome::DiscoveryProgress>),
    Panicked(Option<shared::navidrome::DiscoveryProgress>),
}

/// Finalizes `user_id`'s `DISCOVERY_PROGRESS` entry and atomically drains any rolling profiles
/// queued while this run was active (holding `DISCOVERY_PROGRESS` across both so a concurrent
/// `start_targeted_rolling_generation` can never queue after drain).
#[cfg(feature = "server")]
pub(crate) async fn finalize_progress_and_drain(
    user_id: &str,
    outcome: Result<
        Result<shared::navidrome::GenerationResult, Failure>,
        Box<dyn std::any::Any + Send>,
    >,
) -> (FinalizedRun, Vec<shared::recommendation::DiscoveryProfile>) {
    use shared::navidrome::{GenerationStatus, ProfilePhase};

    let mut map = crate::globals::DISCOVERY_PROGRESS.write().await;
    let finalized = match outcome {
        Ok(Ok(result)) => {
            let snapshot = map.get_mut(user_id).map(|p| {
                p.status = GenerationStatus::Complete;
                p.completed_at = Some(chrono::Utc::now().to_rfc3339());
                for pp in &mut p.profiles {
                    if pp.phase != ProfilePhase::Skipped {
                        pp.phase = ProfilePhase::Done;
                        pp.current = pp.total;
                    }
                }
                p.result = Some(result);
                p.clone()
            });
            FinalizedRun::Complete(snapshot)
        }
        Ok(Err(e)) => {
            let snapshot = map.get_mut(user_id).map(|p| {
                p.status = GenerationStatus::Error;
                p.completed_at = Some(chrono::Utc::now().to_rfc3339());
                p.failure = Some(e);
                p.clone()
            });
            FinalizedRun::Error(snapshot)
        }
        Err(_) => {
            warn!("Discovery generation task panicked for user {}", user_id);
            let snapshot = map.get_mut(user_id).map(|p| {
                p.status = GenerationStatus::Error;
                p.completed_at = Some(chrono::Utc::now().to_rfc3339());
                p.failure = Some(Failure::new(
                    FailureCode::ServerRestarted,
                    Stage::Playlist,
                    RetryAdvice::SameSourceLater,
                    "Discovery generation stopped unexpectedly",
                ));
                p.clone()
            });
            FinalizedRun::Panicked(snapshot)
        }
    };
    let queued = drain_pending_generation_profiles(user_id);
    (finalized, queued)
}

#[cfg(feature = "server")]
pub(crate) fn broadcast_finalized_progress(user_id: &str, finalized: FinalizedRun) {
    let u = UserId::new(user_id);
    match finalized {
        FinalizedRun::Complete(snapshot) => {
            if let Some(p) = snapshot {
                crate::events::broadcast_discovery_progress(&u, p);
            }
            crate::events::notify_user(
                &u,
                &[
                    shared::events::StateDomain::Discovery,
                    shared::events::StateDomain::Mixes,
                    shared::events::StateDomain::Playlists,
                ],
                None,
                None,
            );
        }
        FinalizedRun::Error(snapshot) => {
            if let Some(p) = snapshot {
                crate::events::broadcast_discovery_progress(&u, p);
            }
            crate::events::notify_user(
                &u,
                &[
                    shared::events::StateDomain::Discovery,
                    shared::events::StateDomain::Mixes,
                ],
                None,
                None,
            );
        }
        FinalizedRun::Panicked(snapshot) => {
            if let Some(p) = snapshot {
                crate::events::broadcast_discovery_progress(&u, p);
            }
            crate::events::notify_user(
                &u,
                &[
                    shared::events::StateDomain::Discovery,
                    shared::events::StateDomain::Mixes,
                ],
                None,
                None,
            );
        }
    }
}

/// Starts targeted rolling discovery generation for newly enabled empty `profiles`.
///
/// Re-verifies live `UserSettings` before claiming `DISCOVERY_PROGRESS`, claims synchronously, and
/// broadcasts `DiscoveryProgress` + `StateDomain` updates before spawning the background task so
/// clients immediately see `Pending`/`Preparing`. If another discovery run is already active for
/// `user_id`, queues `profiles` in `PENDING_GENERATION_PROFILES` so they run right after the
/// active run finishes.
#[cfg(feature = "server")]
pub(crate) async fn start_targeted_rolling_generation(
    user_id: &str,
    profiles: Vec<shared::recommendation::DiscoveryProfile>,
) {
    use futures::FutureExt;

    let unique_profiles = filter_live_enabled_profiles_in(&crate::db::DB, user_id, profiles).await;
    if unique_profiles.is_empty()
        || !automatic_discovery_ready(user_id, DiscoveryStart::Automatic).await
    {
        return;
    }

    let initial_progress = build_initial_progress_for_profiles(&unique_profiles);
    let mut prev_progress: Option<shared::navidrome::DiscoveryProgress> = None;
    let claimed = {
        let mut map = crate::globals::DISCOVERY_PROGRESS.write().await;
        let existing = map.get(user_id).cloned();
        match claim_run(&mut map, user_id, initial_progress.clone()) {
            Ok(()) => {
                prev_progress = existing;
                true
            }
            Err(_) => {
                queue_pending_generation_profiles(user_id, unique_profiles.clone());
                false
            }
        }
    };

    let u = UserId::new(user_id);
    if !claimed {
        crate::events::notify_user(
            &u,
            &[
                shared::events::StateDomain::Mixes,
                shared::events::StateDomain::Discovery,
            ],
            None,
            None,
        );
        return;
    }

    crate::events::broadcast_discovery_progress(&u, initial_progress.clone());
    crate::events::notify_user(
        &u,
        &[
            shared::events::StateDomain::Mixes,
            shared::events::StateDomain::Discovery,
            shared::events::StateDomain::Playlists,
        ],
        None,
        None,
    );

    let uid = user_id.to_string();
    tokio::spawn(async move {
        let mut targets = unique_profiles;
        let mut claimed_started_at = initial_progress.started_at;
        let mut prior_progress = prev_progress;
        loop {
            let outcome = std::panic::AssertUnwindSafe(
                generate_discovery_playlist_for_profiles(&uid, Some(targets.clone()), false),
            )
            .catch_unwind()
            .await;

            if matches!(
                &outcome,
                Ok(Err(f)) if f.code == FailureCode::AlreadyRunning
            ) {
                let restored_broadcast = {
                    let mut map = crate::globals::DISCOVERY_PROGRESS.write().await;
                    queue_pending_generation_profiles(&uid, targets);
                    if map
                        .get(&uid)
                        .and_then(|p| p.started_at.as_deref())
                        == claimed_started_at.as_deref()
                    {
                        match prior_progress.take() {
                            Some(prev) => {
                                map.insert(uid.clone(), prev.clone());
                                Some(prev)
                            }
                            None => {
                                map.remove(&uid);
                                Some(shared::navidrome::DiscoveryProgress::default())
                            }
                        }
                    } else {
                        None
                    }
                };
                let next_u = UserId::new(&uid);
                if let Some(p) = restored_broadcast {
                    crate::events::broadcast_discovery_progress(&next_u, p);
                }
                crate::events::notify_user(
                    &next_u,
                    &[
                        shared::events::StateDomain::Discovery,
                        shared::events::StateDomain::Mixes,
                    ],
                    None,
                    None,
                );
                break;
            }

            let (finalized, queued) = finalize_progress_and_drain(&uid, outcome).await;
            broadcast_finalized_progress(&uid, finalized);
            let next_targets =
                filter_live_enabled_profiles_in(&crate::db::DB, &uid, queued).await;
            if next_targets.is_empty() {
                break;
            }
            let next_progress = build_initial_progress_for_profiles(&next_targets);
            let mut next_prior = None;
            let next_claimed = {
                let mut map = crate::globals::DISCOVERY_PROGRESS.write().await;
                let existing = map.get(&uid).cloned();
                match claim_run(&mut map, &uid, next_progress.clone()) {
                    Ok(()) => {
                        next_prior = existing;
                        true
                    }
                    Err(_) => {
                        queue_pending_generation_profiles(&uid, next_targets.clone());
                        false
                    }
                }
            };
            if !next_claimed {
                break;
            }
            let next_u = UserId::new(&uid);
            crate::events::broadcast_discovery_progress(&next_u, next_progress.clone());
            crate::events::notify_user(
                &next_u,
                &[
                    shared::events::StateDomain::Mixes,
                    shared::events::StateDomain::Discovery,
                    shared::events::StateDomain::Playlists,
                ],
                None,
                None,
            );
            claimed_started_at = next_progress.started_at;
            prior_progress = next_prior;
            targets = next_targets;
        }
    });
}

#[cfg(feature = "server")]
async fn update_progress(
    user_id: &str,
    profile: &str,
    phase: shared::navidrome::ProfilePhase,
    current: u32,
    total: u32,
) {
    let (snapshot, phase_changed) = {
        let mut map = crate::globals::DISCOVERY_PROGRESS.write().await;
        if let Some(progress) = map.get_mut(user_id) {
            let mut changed = false;
            if let Some(pp) = progress.profiles.iter_mut().find(|p| p.profile == profile) {
                changed = pp.phase != phase;
                pp.phase = phase;
                pp.current = current;
                pp.total = total;
            }
            (Some(progress.clone()), changed)
        } else {
            (None, false)
        }
    };
    if let Some(progress) = snapshot {
        let u = UserId::new(user_id);
        crate::events::broadcast_discovery_progress(&u, progress);
        if phase_changed {
            crate::events::notify_user(&u, &[shared::events::StateDomain::Mixes], None, None);
        }
    }
}

#[cfg(feature = "server")]
fn seasonal_progress_label(def: &shared::recommendation::ContextualMixDefinition) -> String {
    crate::core::contextual::seasonal_progress_label(def)
}

#[cfg(feature = "server")]
async fn upsert_progress(
    user_id: &str,
    profile: &str,
    phase: shared::navidrome::ProfilePhase,
    current: u32,
    total: u32,
) {
    let (snapshot, phase_changed) = {
        let mut map = crate::globals::DISCOVERY_PROGRESS.write().await;
        if let Some(progress) = map.get_mut(user_id) {
            let changed =
                if let Some(pp) = progress.profiles.iter_mut().find(|p| p.profile == profile) {
                    let prev = pp.phase;
                    pp.phase = phase;
                    pp.current = current;
                    pp.total = total;
                    prev != phase
                } else {
                    progress.profiles.push(shared::navidrome::ProfileProgress {
                        profile: profile.to_string(),
                        phase,
                        current,
                        total,
                    });
                    true
                };
            (Some(progress.clone()), changed)
        } else {
            (None, false)
        }
    };
    if let Some(progress) = snapshot {
        let u = UserId::new(user_id);
        crate::events::broadcast_discovery_progress(&u, progress);
        if phase_changed {
            crate::events::notify_user(&u, &[shared::events::StateDomain::Mixes], None, None);
        }
    }
}

#[cfg(feature = "server")]
type SeasonalWorkItem = (
    shared::recommendation::ContextualMixDefinition,
    Option<crate::models::contextual::ContextualMixStateRow>,
    usize,
);

#[cfg(feature = "server")]
async fn register_seasonal_progress_profiles(user_id: &str, work: &[SeasonalWorkItem]) {
    if work.is_empty() {
        return;
    }
    let (snapshot, added) = {
        let mut map = crate::globals::DISCOVERY_PROGRESS.write().await;
        let Some(progress) = map.get_mut(user_id) else {
            return;
        };
        let mut added = false;
        for (def, _, needed) in work {
            let label = seasonal_progress_label(def);
            if !progress.profiles.iter().any(|p| p.profile == label) {
                progress.profiles.push(shared::navidrome::ProfileProgress {
                    profile: label,
                    phase: shared::navidrome::ProfilePhase::Waiting,
                    current: 0,
                    total: *needed as u32,
                });
                added = true;
            }
        }
        (progress.clone(), added)
    };
    let u = UserId::new(user_id);
    crate::events::broadcast_discovery_progress(&u, snapshot);
    if added {
        crate::events::notify_user(&u, &[shared::events::StateDomain::Mixes], None, None);
    }
}

#[cfg(feature = "server")]
const SEASONAL_REFILL_DEBOUNCE: tokio::time::Duration = tokio::time::Duration::from_secs(12);

#[cfg(feature = "server")]
const SEASONAL_DRY_RUN_COOLDOWN: tokio::time::Duration = tokio::time::Duration::from_secs(10 * 60);

#[cfg(feature = "server")]
const SEASONAL_ALREADY_RUNNING_MAX_RETRIES: u8 = 3;

#[cfg(feature = "server")]
#[derive(Debug, Default)]
pub(crate) struct SeasonalGenerationOutcome {
    pub total_imported: u32,
    /// Completed refills and their import counts. Cancelled refills never start a dry-run cooldown.
    pub per_slug_imported: HashMap<String, u32>,
}

#[cfg(feature = "server")]
#[derive(Debug, Default)]
struct SeasonalRefillState {
    pending_slugs: std::collections::HashSet<String>,
    worker_active: bool,
    in_flight: bool,
    dirty: bool,
    already_running_retries: u8,
    debounce_until: Option<tokio::time::Instant>,
    dry_run_at: HashMap<String, tokio::time::Instant>,
}

#[cfg(feature = "server")]
struct SeasonalRefillScheduler {
    states: std::sync::Mutex<HashMap<String, SeasonalRefillState>>,
    debounce: tokio::time::Duration,
    dry_run_cooldown: tokio::time::Duration,
}

#[cfg(feature = "server")]
impl SeasonalRefillScheduler {
    fn new(debounce: tokio::time::Duration, dry_run_cooldown: tokio::time::Duration) -> Self {
        Self {
            states: std::sync::Mutex::new(HashMap::new()),
            debounce,
            dry_run_cooldown,
        }
    }

    fn is_on_dry_run_cooldown(
        &self,
        state: &SeasonalRefillState,
        slug: &str,
        at: tokio::time::Instant,
    ) -> bool {
        state
            .dry_run_at
            .get(slug)
            .is_some_and(|&dry_at| at.saturating_duration_since(dry_at) < self.dry_run_cooldown)
    }

    fn prune_if_idle(
        &self,
        states: &mut HashMap<String, SeasonalRefillState>,
        user_id: &str,
        now: tokio::time::Instant,
    ) {
        if let Some(entry) = states.get_mut(user_id) {
            entry
                .dry_run_at
                .retain(|_, dry_at| now.saturating_duration_since(*dry_at) < self.dry_run_cooldown);
            if !entry.worker_active
                && !entry.in_flight
                && entry.pending_slugs.is_empty()
                && entry.dry_run_at.is_empty()
            {
                states.remove(user_id);
            }
        }
    }

    fn schedule_with_runner<F, Fut>(
        self: &Arc<Self>,
        user_id: String,
        pack_slug: String,
        runner: F,
    ) -> bool
    where
        F: Fn(String, std::collections::HashSet<String>) -> Fut + Send + Sync + 'static,
        Fut: std::future::Future<Output = Result<SeasonalGenerationOutcome, Failure>>
            + Send
            + 'static,
    {
        let slug = pack_slug.trim().to_string();
        if user_id.trim().is_empty() || slug.is_empty() {
            return false;
        }
        let Ok(handle) = tokio::runtime::Handle::try_current() else {
            return false;
        };

        let now = tokio::time::Instant::now();
        let deadline = now + self.debounce;
        let should_spawn = {
            let mut states = self
                .states
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            let entry = states.entry(user_id.clone()).or_default();
            if self.is_on_dry_run_cooldown(entry, &slug, deadline) {
                debug!(
                    "Seasonal refill for '{}' (user {}) skipped: dry-run cooldown active",
                    slug, user_id
                );
                return false;
            }
            entry.pending_slugs.insert(slug);
            entry.debounce_until = Some(deadline);
            entry.already_running_retries = 0;
            if entry.in_flight {
                entry.dirty = true;
            }
            if entry.worker_active {
                false
            } else {
                entry.worker_active = true;
                true
            }
        };

        if should_spawn {
            let scheduler = Arc::clone(self);
            handle.spawn(async move {
                scheduler.run_worker(user_id, runner).await;
            });
        }
        true
    }

    async fn run_worker<F, Fut>(self: Arc<Self>, user_id: String, runner: F)
    where
        F: Fn(String, std::collections::HashSet<String>) -> Fut + Send + Sync + 'static,
        Fut: std::future::Future<Output = Result<SeasonalGenerationOutcome, Failure>>
            + Send
            + 'static,
    {
        struct WorkerResetGuard {
            scheduler: Arc<SeasonalRefillScheduler>,
            user_id: String,
            armed: bool,
        }
        impl Drop for WorkerResetGuard {
            fn drop(&mut self) {
                if !self.armed {
                    return;
                }
                let mut states = self
                    .scheduler
                    .states
                    .lock()
                    .unwrap_or_else(|poisoned| poisoned.into_inner());
                if let Some(entry) = states.get_mut(&self.user_id) {
                    entry.worker_active = false;
                    entry.in_flight = false;
                    entry.dirty = false;
                    entry.debounce_until = None;
                }
            }
        }

        let mut guard = WorkerResetGuard {
            scheduler: Arc::clone(&self),
            user_id: user_id.clone(),
            armed: true,
        };

        loop {
            loop {
                let sleep_until = {
                    let states = self
                        .states
                        .lock()
                        .unwrap_or_else(|poisoned| poisoned.into_inner());
                    states.get(&user_id).and_then(|e| e.debounce_until)
                };
                match sleep_until {
                    Some(deadline) => {
                        let now = tokio::time::Instant::now();
                        if now < deadline {
                            tokio::time::sleep_until(deadline).await;
                        } else {
                            break;
                        }
                    }
                    None => break,
                }
            }

            let batch_slugs = {
                let now = tokio::time::Instant::now();
                let mut states = self
                    .states
                    .lock()
                    .unwrap_or_else(|poisoned| poisoned.into_inner());
                let Some(entry) = states.get_mut(&user_id) else {
                    guard.armed = false;
                    return;
                };
                if let Some(deadline) = entry.debounce_until {
                    if now < deadline {
                        continue;
                    }
                }
                let raw_slugs = std::mem::take(&mut entry.pending_slugs);
                let eligible: std::collections::HashSet<String> = raw_slugs
                    .into_iter()
                    .filter(|slug| !self.is_on_dry_run_cooldown(entry, slug, now))
                    .collect();
                entry.debounce_until = None;
                entry.dirty = false;
                if eligible.is_empty() {
                    entry.worker_active = false;
                    entry.in_flight = false;
                    self.prune_if_idle(&mut states, &user_id, now);
                    guard.armed = false;
                    return;
                }
                entry.in_flight = true;
                eligible
            };

            let outcome = runner(user_id.clone(), batch_slugs.clone()).await;

            let should_continue = {
                let now = tokio::time::Instant::now();
                let mut states = self
                    .states
                    .lock()
                    .unwrap_or_else(|poisoned| poisoned.into_inner());
                let Some(entry) = states.get_mut(&user_id) else {
                    guard.armed = false;
                    return;
                };
                entry.in_flight = false;

                match &outcome {
                    Ok(gen) => {
                        entry.already_running_retries = 0;
                        for (slug, &imported) in &gen.per_slug_imported {
                            if imported > 0 {
                                entry.dry_run_at.remove(slug);
                            } else {
                                entry.dry_run_at.insert(slug.clone(), now);
                            }
                        }
                    }
                    Err(f) if f.code == FailureCode::AlreadyRunning => {
                        if entry.already_running_retries < SEASONAL_ALREADY_RUNNING_MAX_RETRIES {
                            entry.already_running_retries += 1;
                            for slug in batch_slugs {
                                entry.pending_slugs.insert(slug);
                            }
                            entry.dirty = true;
                            let retry_delay = self.debounce.saturating_mul(2);
                            entry.debounce_until = Some(now + retry_delay);
                            info!(
                                "Seasonal refill for user {}: discovery generation already running, scheduling retry {}/{}",
                                user_id,
                                entry.already_running_retries,
                                SEASONAL_ALREADY_RUNNING_MAX_RETRIES
                            );
                        } else {
                            entry.already_running_retries = 0;
                            info!(
                                "Seasonal refill for user {}: discovery generation still running after {} retries, deferring to scheduled automation",
                                user_id, SEASONAL_ALREADY_RUNNING_MAX_RETRIES
                            );
                        }
                    }
                    Err(f)
                        if matches!(
                            f.code,
                            FailureCode::InvalidInput | FailureCode::FolderRequired
                        ) =>
                    {
                        debug!(
                            "Seasonal refill for user {} skipped: {}",
                            user_id, f.message
                        );
                    }
                    Err(f) => {
                        warn!(
                            "Seasonal refill for user {} failed: {}",
                            user_id,
                            crate::core::logged(f)
                        );
                    }
                }

                let has_eligible_followup = entry.dirty
                    && entry.pending_slugs.iter().any(|slug| {
                        let check_at = entry.debounce_until.map_or(now, |d| d.max(now));
                        !self.is_on_dry_run_cooldown(entry, slug, check_at)
                    });

                if has_eligible_followup {
                    true
                } else {
                    entry.pending_slugs.clear();
                    entry.dirty = false;
                    entry.debounce_until = None;
                    entry.worker_active = false;
                    self.prune_if_idle(&mut states, &user_id, now);
                    guard.armed = false;
                    false
                }
            };

            if !should_continue {
                return;
            }
        }
    }
}

#[cfg(feature = "server")]
static SEASONAL_REFILL: LazyLock<Arc<SeasonalRefillScheduler>> = LazyLock::new(|| {
    Arc::new(SeasonalRefillScheduler::new(
        SEASONAL_REFILL_DEBOUNCE,
        SEASONAL_DRY_RUN_COOLDOWN,
    ))
});

/// Schedules a debounced background refill for `pack_slug` of `user_id` after a seasonal track
/// is dropped or an underfilled active seasonal mix is refreshed.
///
/// Rapid consecutive drops coalesce inside `SEASONAL_REFILL_DEBOUNCE`, drops arriving while a
/// refill is in flight set `dirty = true` to run one follow-up pass after finishing, and dry runs
/// (`0` newly imported tracks) enter a per-slug `SEASONAL_DRY_RUN_COOLDOWN`.
#[cfg(feature = "server")]
pub fn schedule_seasonal_refill(user_id: String, pack_slug: String) {
    SEASONAL_REFILL.schedule_with_runner(user_id, pack_slug, |uid, slugs| async move {
        generate_seasonal_pack_for_slugs(&uid, &slugs).await
    });
}

#[cfg(feature = "server")]
async fn collect_seasonal_work_for_slugs_in(
    db: &sqlx::SqlitePool,
    user_id: &str,
    folder_id: &str,
    now: chrono::DateTime<chrono::Utc>,
    slug_filter: Option<&std::collections::HashSet<String>>,
) -> Result<(shared::recommendation::UserCultureProfile, Vec<SeasonalWorkItem>), Failure> {
    let (stored_culture, active_seasonal) =
        crate::core::contextual::list_calendar_active_seasonal_defs_in(db, user_id, now)
            .await
            .map_err(|e| run_database_failure(Stage::Input, e))?;

    let mut work = Vec::new();
    for (def, state) in active_seasonal {
        if let Some(allowed) = slug_filter {
            if !allowed.contains(&def.slug) {
                continue;
            }
        }
        let existing =
            crate::core::discovery::seasonal_pack_size_in(db, user_id, folder_id, &def.slug, now)
                .await
                .unwrap_or(0);
        let needed = (def.target_tracks as usize).saturating_sub(existing);
        if needed > 0 {
            work.push((def, state, needed));
        }
    }
    Ok((stored_culture, work))
}

#[cfg(feature = "server")]
async fn collect_seasonal_work(
    user_id: &str,
    folder_id: &str,
    now: chrono::DateTime<chrono::Utc>,
) -> Result<(shared::recommendation::UserCultureProfile, Vec<SeasonalWorkItem>), Failure> {
    collect_seasonal_work_for_slugs_in(&crate::db::DB, user_id, folder_id, now, None).await
}

/// Returns true when a refreshed contextual mix summary represents a calendar-active `Seasonal`
/// mix for `user_id` (with discovery and seasonal mixes enabled) whose staged pending track count
/// is below `target_tracks`.
#[cfg(feature = "server")]
async fn should_schedule_seasonal_refill_on_refresh_in(
    db: &sqlx::SqlitePool,
    user_id: &str,
    summary: &shared::recommendation::ContextualMixSummary,
    now: chrono::DateTime<chrono::Utc>,
) -> bool {
    if summary.kind != shared::recommendation::ContextualMixKind::Seasonal {
        return false;
    }
    let Ok(settings) = UserSettings::get_in(db, user_id).await else {
        return false;
    };
    if !settings.discovery_enabled || !settings.discovery_seasonal_enabled {
        return false;
    }
    let Ok(Some(folder)) = Folder::get_for_user_in(db, user_id).await else {
        return false;
    };
    let filter = std::collections::HashSet::from([summary.slug.clone()]);
    matches!(
        collect_seasonal_work_for_slugs_in(db, user_id, &folder.id, now, Some(&filter)).await,
        Ok((_, work)) if !work.is_empty()
    )
}

#[cfg(feature = "server")]
use crate::auth::UserId;
#[cfg(feature = "server")]
use crate::import_queue::{Duplicates, ImportJob, IMPORT_QUEUE};
#[cfg(feature = "server")]
use crate::models::discovery_playlist::DiscoveryTrackRow;
#[cfg(feature = "server")]
use crate::models::folder::Folder;
#[cfg(feature = "server")]
use crate::models::user_settings::UserSettings;
#[cfg(feature = "server")]
use crate::server_fns::download::enqueue::{
    enqueue_claimed, held_failure, not_enqueued_failure, transfer_key,
};
#[cfg(feature = "server")]
use crate::server_fns::download::failover::{self, SourcePool};
#[cfg(feature = "server")]
use crate::server_fns::download::monitor::{
    await_ended, cancel_abandoned, read_pending_retry, remove_ended_transfers, transfer_by_id,
    FAILED_STATE_CONFIRM,
};
#[cfg(feature = "server")]
use crate::transfer_registry::{BatchRef, TransferKey, TransferOwner, TransferRegistry};
#[cfg(feature = "server")]
use crate::AuthSession;

#[cfg(feature = "server")]
use super::{failure_error, server_error};
#[cfg(feature = "server")]
use crate::core::curation::{keep_pick_in, KeepPick, LiveCurationNavidrome};
#[cfg(feature = "server")]
use crate::core::discovery::{
    claim_run, current_progress, discovery_disabled, discovery_folder_required, generation_running,
    parse_profiles, remove_in_with_mbid, start_in, DiscoveryEffects, Replace,
};
#[cfg(feature = "server")]
use crate::core::recommend::{automatic_discovery_ready, DiscoveryStart};
#[cfg(feature = "server")]
use crate::core::{database_failure, target_unwritable};
#[cfg(feature = "server")]
use shared::failure::{Failure, FailureCode, RetryAdvice, Stage};
#[cfg(feature = "server")]
use shared::navidrome::DiscoveryProgress;

/// A database error of a generation run, shown as the database's own text.
#[cfg(feature = "server")]
fn run_database_failure(stage: Stage, e: String) -> Failure {
    database_failure(stage, &e).with_message(e)
}

/// Get the current user's discovery configuration
#[get("/api/discovery/config", auth: AuthSession)]
pub async fn get_discovery_config() -> Result<DiscoveryConfig, ServerFnError> {
    let settings = UserSettings::get(&auth.0.user_id)
        .await
        .map_err(server_error)?;
    let folder = Folder::get_for_user(&auth.0.user_id)
        .await
        .map_err(server_error)?;
    let (folder_id, folder_name) = match folder {
        Some(f) => (Some(f.id), Some(f.name)),
        None => (None, None),
    };
    let track_counts = settings.parse_track_counts();
    let lifetime_days = settings.parse_lifetime_days();
    let playlist_names =
        serde_json::from_str(&settings.discovery_playlist_name).unwrap_or_default();
    let latest = crate::models::engine_report::EngineReportRow::latest_per_profile_in(
        &crate::db::DB,
        &auth.0.user_id,
    )
    .await
    .map_err(server_error)?;
    Ok(DiscoveryConfig {
        enabled: settings.discovery_enabled,
        skip_live_recordings: settings.discovery_skip_live_recordings,
        folder_id,
        folder_name,
        track_counts,
        lifetime_days,
        profiles: settings.discovery_profiles,
        playlist_names,
        last_generated_at: settings.discovery_last_generated_at,
        last_run: crate::core::recommend::last_run_of(latest),
    })
}

/// Get discovery tracks for the current user's library folder
#[get("/api/discovery/tracks", auth: AuthSession)]
pub async fn get_discovery_tracks() -> Result<Vec<DiscoveryTrack>, ServerFnError> {
    let folder = Folder::get_for_user(&auth.0.user_id)
        .await
        .map_err(server_error)?;
    if let Some(folder) = folder {
        let mut tracks = DiscoveryTrackRow::get_by_folder(&folder.id)
            .await
            .map_err(server_error)?;
        crate::core::contextual::reconcile_and_hydrate_discovery_tracks_in(
            &crate::db::DB,
            &crate::core::index::ServerNavidrome,
            crate::config::CONFIG.navidrome_music_path(),
            &auth.0.user_id,
            &mut tracks,
        )
        .await;
        Ok(tracks)
    } else {
        Ok(vec![])
    }
}

/// Authoritative latest discovery status (lowercased) per requested `song_id` owned by the
/// authenticated user (capped to 500 unique non-empty IDs; unknown IDs are omitted).
#[post("/api/discovery/statuses", auth: AuthSession)]
pub async fn get_discovery_statuses(
    song_ids: Vec<String>,
) -> Result<std::collections::HashMap<String, String>, ServerFnError> {
    crate::core::discovery::get_discovery_statuses_in(&crate::db::DB, &auth.0.user_id, &song_ids)
        .await
        .map_err(server_error)
}

#[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
pub struct TrackActionRequest {
    pub track_id: String,
}

#[post("/api/discovery/promote", auth: AuthSession)]
pub async fn promote_discovery_track(req: TrackActionRequest) -> Result<(), ServerFnError> {
    let effects: Arc<dyn DiscoveryEffects> = Arc::new(LiveDiscovery);
    let keep = KeepPick {
        track_id: &req.track_id,
        target_folder_id: None,
        replace: Replace::Guarded(crate::core::delete_guard::Origin::Ui),
    };
    keep_pick_in(
        &crate::core::delete_guard::Guard::live(),
        &LiveCurationNavidrome(&crate::core::index::ServerNavidrome),
        &effects,
        &IMPORT_QUEUE,
        &auth.0,
        keep,
    )
    .await
    .map(|_| ())
    .map_err(|n| failure_error(n.into_failure()))
}

#[post("/api/discovery/remove", auth: AuthSession)]
pub async fn remove_discovery_track(req: TrackActionRequest) -> Result<(), ServerFnError> {
    let user = auth.0.id();
    let recording_mbid = crate::core::listenbrainz_feedback::lookup_discovery_recording_mbid(
        &crate::db::DB,
        &crate::core::index::ServerNavidrome,
        &user,
        &req.track_id,
    )
    .await;
    let removed = remove_in_with_mbid(
        &crate::db::DB,
        &IMPORT_QUEUE,
        &user,
        &req.track_id,
        recording_mbid.as_deref(),
    )
    .await
    .map_err(|n| failure_error(n.into_failure()))?;
    crate::core::listenbrainz_feedback::spawn_publish_drop(
        (*crate::db::DB).clone(),
        &auth.0.user_id,
        recording_mbid.as_deref(),
        &removed,
    );
    LiveDiscovery.refill_season(&user, &removed);
    crate::core::scan::spawn_quick_scan(user);
    Ok(())
}

#[post("/api/discovery/start-generation", auth: AuthSession)]
pub async fn start_discovery_generation() -> Result<(), ServerFnError> {
    start_in(&crate::db::DB, &LiveDiscovery, &auth.0)
        .await
        .map(|_| ())
        .map_err(failure_error)
}

#[get("/api/discovery/progress", auth: AuthSession)]
pub async fn get_discovery_progress(
) -> Result<Option<shared::navidrome::DiscoveryProgress>, ServerFnError> {
    let progress = LiveDiscovery.current(&auth.0.id()).await;
    Ok(progress.and_then(|p| current_progress(&p, chrono::Utc::now())))
}

#[get("/api/discovery/culture-profile", auth: AuthSession)]
pub async fn get_culture_profile(
) -> Result<shared::recommendation::UserCultureProfile, ServerFnError> {
    crate::core::contextual::get_culture_profile_in(&crate::db::DB, &auth.0.user_id)
        .await
        .map_err(failure_error)
}

#[post("/api/discovery/culture-profile", auth: AuthSession)]
pub async fn update_culture_profile(
    req: shared::recommendation::UpdateCultureProfileRequest,
) -> Result<shared::recommendation::UserCultureProfile, ServerFnError> {
    crate::core::contextual::update_culture_profile_in(&crate::db::DB, &auth.0.user_id, req)
        .await
        .map_err(failure_error)
}

#[get("/api/discovery/contextual-mixes?local_hour&local_weekday&utc_offset_minutes&lat&lon", auth: AuthSession, headers: axum::http::HeaderMap)]
pub async fn list_active_contextual_mixes(
    local_hour: Option<u8>,
    local_weekday: Option<u8>,
    utc_offset_minutes: Option<i16>,
    lat: Option<f64>,
    lon: Option<f64>,
) -> Result<Vec<shared::recommendation::ContextualMixSummary>, ServerFnError> {
    let client_coords =
        crate::core::weather::validate_client_coords(lat, lon).map_err(failure_error)?;
    let culture = crate::core::contextual::get_culture_profile_in(&crate::db::DB, &auth.0.user_id)
        .await
        .unwrap_or_default();
    let client_ip = crate::core::weather::extract_public_client_ip(&headers);
    let (weather, weather_expiry_ms) =
        crate::core::weather::resolve_weather_for_profile_with_expiry(
            &culture,
            client_coords,
            client_ip,
        )
        .await;
    crate::core::contextual::list_active_contextual_mixes_with_weather_expiry_in(
        &crate::db::DB,
        &crate::core::index::ServerNavidrome,
        crate::config::CONFIG.navidrome_music_path(),
        &auth.0,
        chrono::Utc::now(),
        local_hour,
        local_weekday,
        utc_offset_minutes,
        weather,
        weather_expiry_ms,
    )
    .await
    .map_err(failure_error)
}

#[get("/api/discovery/mix-definitions", auth: AuthSession)]
pub async fn list_contextual_mix_definitions(
) -> Result<Vec<shared::recommendation::ContextualMixDefinition>, ServerFnError> {
    crate::core::contextual::list_mix_definitions_in(&crate::db::DB, &auth.0)
        .await
        .map_err(failure_error)
}

#[post("/api/discovery/mix-definitions", auth: AuthSession)]
pub async fn upsert_contextual_mix_definition(
    req: shared::recommendation::UpsertContextualMixRequest,
) -> Result<shared::recommendation::ContextualMixDefinition, ServerFnError> {
    crate::core::contextual::upsert_mix_definition_in(&crate::db::DB, &auth.0, req)
        .await
        .map_err(failure_error)
}

#[post("/api/discovery/mix-definitions/delete", auth: AuthSession)]
pub async fn delete_contextual_mix_definition(slug: String) -> Result<(), ServerFnError> {
    crate::core::contextual::delete_mix_definition_in(&crate::db::DB, &auth.0, &slug)
        .await
        .map_err(failure_error)
}

#[post("/api/discovery/mix-definitions/enabled", auth: AuthSession)]
pub async fn set_contextual_mix_enabled(
    req: shared::recommendation::SetMixEnabledRequest,
) -> Result<shared::recommendation::ContextualMixDefinition, ServerFnError> {
    crate::core::contextual::set_mix_enabled_in(&crate::db::DB, &auth.0, req)
        .await
        .map_err(failure_error)
}

#[get("/api/discovery/contextual-mixes/playlist?slug&sync", auth: AuthSession)]
pub async fn get_contextual_mix_playlist(
    slug: String,
    sync: Option<bool>,
) -> Result<shared::recommendation::ContextualMixPlaylist, ServerFnError> {
    crate::core::contextual::resolve_contextual_mix_playlist_in(
        &crate::db::DB,
        &crate::core::index::ServerNavidrome,
        crate::config::CONFIG.navidrome_music_path(),
        &auth.0,
        &slug,
        sync.unwrap_or(false),
        chrono::Utc::now(),
    )
    .await
    .map_err(failure_error)
}

#[post("/api/discovery/contextual/refresh", auth: AuthSession)]
pub async fn refresh_contextual_mix(
    slug: String,
) -> Result<shared::recommendation::ContextualMixPlaylist, ServerFnError> {
    crate::core::catalog::invalidate_user_catalog_cache(&auth.0.user_id);
    let now = chrono::Utc::now();
    let playlist = crate::core::contextual::resolve_contextual_mix_playlist_in(
        &crate::db::DB,
        &crate::core::index::ServerNavidrome,
        crate::config::CONFIG.navidrome_music_path(),
        &auth.0,
        &slug,
        false,
        now,
    )
    .await
    .map_err(failure_error)?;
    if should_schedule_seasonal_refill_on_refresh_in(
        &crate::db::DB,
        &auth.0.user_id,
        &playlist.summary,
        now,
    )
    .await
    {
        schedule_seasonal_refill(auth.0.user_id.clone(), playlist.summary.slug.clone());
    }
    Ok(playlist)
}

#[post("/api/discovery/seasonal/steer", auth: AuthSession)]
pub async fn steer_seasonal_pack(
    req: shared::recommendation::SteerSeasonalPackRequest,
) -> Result<shared::recommendation::ContextualMixSummary, ServerFnError> {
    crate::core::contextual::steer_seasonal_pack_in(
        &crate::db::DB,
        &crate::core::index::ServerNavidrome,
        crate::config::CONFIG.navidrome_music_path(),
        &auth.0,
        &req.slug,
        req.steering,
        chrono::Utc::now(),
    )
    .await
    .map_err(failure_error)
}

#[get("/api/discovery/triage", auth: AuthSession)]
pub async fn list_triage_queue() -> Result<Vec<DiscoveryTrack>, ServerFnError> {
    crate::core::contextual::list_triage_queue_in(
        &crate::db::DB,
        &crate::core::index::ServerNavidrome,
        crate::config::CONFIG.navidrome_music_path(),
        &auth.0.user_id,
    )
    .await
    .map_err(failure_error)
}

#[get("/api/discovery/pending", auth: AuthSession)]
pub async fn list_pending_discovery_tracks() -> Result<Vec<DiscoveryTrack>, ServerFnError> {
    crate::core::contextual::list_pending_discovery_in(
        &crate::db::DB,
        &crate::core::index::ServerNavidrome,
        crate::config::CONFIG.navidrome_music_path(),
        &auth.0.user_id,
    )
    .await
    .map_err(failure_error)
}

#[post("/api/radio/start", auth: AuthSession)]
pub async fn start_seed_radio(
    req: shared::recommendation::SeedRadioRequest,
) -> Result<shared::recommendation::SeedRadioResponse, ServerFnError> {
    crate::core::endless::start_radio(&auth.0, &req)
        .await
        .map_err(failure_error)
}

/// Discovery as the running server does it: runs in `DISCOVERY_PROGRESS`, the generation in
/// its own task, imports through the library's import queue.
#[cfg(feature = "server")]
pub(crate) struct LiveDiscovery;

#[cfg(feature = "server")]
#[async_trait::async_trait]
impl DiscoveryEffects for LiveDiscovery {
    async fn claim(&self, user: &UserId, progress: DiscoveryProgress) -> Result<(), Failure> {
        if self.current(user).await.is_some_and(|p| !p.is_terminal()) {
            return Err(generation_running());
        }
        if !crate::core::recommend::ready_in(
            &crate::db::DB,
            &crate::core::index::ServerNavidrome,
            &crate::core::recommend::DiscoveryServices::live(),
            user.as_str(),
            DiscoveryStart::Manual,
        )
        .await?
        {
            return Err(crate::core::recommend::no_listening_data());
        }
        let mut map = crate::globals::DISCOVERY_PROGRESS.write().await;
        claim_run(&mut map, &user.to_string(), progress.clone())?;
        drop(map);
        crate::events::broadcast_discovery_progress(user, progress);
        crate::events::notify_user(user, &[shared::events::StateDomain::Mixes], None, None);
        Ok(())
    }

    async fn current(&self, user: &UserId) -> Option<DiscoveryProgress> {
        let map = crate::globals::DISCOVERY_PROGRESS.read().await;
        map.get(&user.to_string()).cloned()
    }

    fn generate(&self, user: &UserId) {
        use futures::FutureExt;

        let uid = user.to_string();
        tokio::spawn(async move {
            let outcome = std::panic::AssertUnwindSafe(generate_discovery_playlist_internal(&uid))
                .catch_unwind()
                .await;
            let (finalized, queued) = finalize_progress_and_drain(&uid, outcome).await;
            broadcast_finalized_progress(&uid, finalized);
            if !queued.is_empty() {
                start_targeted_rolling_generation(&uid, queued).await;
            }
        });
    }

    async fn start_targeted_rolling(
        &self,
        user: &UserId,
        profiles: Vec<shared::recommendation::DiscoveryProfile>,
    ) {
        start_targeted_rolling_generation(&user.to_string(), profiles).await;
    }

    fn scan_kept_seasonal(&self, user: &UserId) {
        let user = user.clone();
        tokio::spawn(async move {
            // The playlist asks for the new path before the scan empties the old one.
            if let Err(e) = reconcile_discovery_playlists(user.as_str()).await {
                warn!("Could not update the seasonal playlists of {user} after a keep: {e}");
            }
            crate::core::scan::spawn_quick_scan(user);
        });
    }

    async fn import(
        &self,
        src: &std::path::Path,
        target: &std::path::Path,
        actor: &UserId,
        replace: Replace,
    ) -> Result<Option<std::path::PathBuf>, Failure> {
        let duplicates = match replace {
            Replace::Guarded(origin) => Duplicates::Guarded {
                actor: actor.clone(),
                origin,
            },
            Replace::Never => Duplicates::Skip,
        };
        crate::import_queue::import_to_library(src, target, duplicates).await
    }
}

/// A track discovery has enqueued and is waiting on, plus the peers it can
/// still fall back to.
#[cfg(feature = "server")]
struct QueuedTrack {
    artist: String,
    track: String,
    album: Option<String>,
    /// slskd's id for the transfer this track is waiting on. slskd keeps
    /// older records of the same peer and file, so only the id tells this
    /// transfer apart.
    transfer_id: String,
    /// The peer and remote filename of that transfer, claimed by `batch`.
    /// Moves to the new peer together with `transfer_id` on every retry.
    key: TransferKey,
    /// This track's own batch: the folder under slskd's download directory
    /// every attempt is enqueued into, and the owner of their registry keys.
    batch: BatchRef,
    /// When this track's transfer was first seen failed, cleared the moment
    /// it is seen in any other state.
    failing_since: Option<tokio::time::Instant>,
    /// When this track's transfer was first seen as a failed attempt slskd
    /// will retry (`read_pending_retry`).
    retry_pending_since: Option<tokio::time::Instant>,
    /// Alternate peers for this track, and how many have been tried.
    pool: SourcePool,
    /// The `(peer, transfer id)` of each attempt this track failed over
    /// from. Each was cancelled at its failover, and `stop_waiting` removes
    /// their records.
    abandoned: Vec<(String, String)>,
    /// Optional serialized `CandidateReason` for contextual/seasonal tracks.
    reason_json: Option<String>,
    /// Optional `CultureBucket` label for contextual/seasonal tracks.
    culture_bucket: Option<String>,
    /// Expected duration in seconds from the selected source metadata, when known.
    expected_duration_s: Option<u32>,
    /// True once this track's claim has been released from `TransferRegistry::global()`.
    released: bool,
}

#[cfg(feature = "server")]
impl QueuedTrack {
    /// Synchronously releases this track's claim from `TransferRegistry::global()` and marks
    /// it released so subsequent drops are no-ops.
    fn release(&mut self) {
        if !self.released {
            TransferRegistry::global().release(&self.key, &self.batch.owner);
            self.released = true;
        }
    }
}

/// The track's import is done or abandoned once it is dropped, so whoever
/// asks for its files next may download them.
#[cfg(feature = "server")]
impl Drop for QueuedTrack {
    fn drop(&mut self) {
        if !self.released {
            TransferRegistry::global().release(&self.key, &self.batch.owner);
            TransferRegistry::global().release_batch(&self.batch.owner);
            self.released = true;
        }
    }
}

/// RAII guard for a single freshly claimed key while `enqueue_claimed` is awaiting, ensuring
/// task cancellation mid-enqueue cannot leak the claim in `TransferRegistry::global()`.
#[cfg(feature = "server")]
struct PendingClaimGuard {
    key: TransferKey,
    owner: TransferOwner,
    armed: bool,
}

#[cfg(feature = "server")]
impl PendingClaimGuard {
    fn new(key: TransferKey, owner: TransferOwner) -> Self {
        Self {
            key,
            owner,
            armed: true,
        }
    }

    fn disarm(&mut self) {
        self.armed = false;
    }
}

#[cfg(feature = "server")]
impl Drop for PendingClaimGuard {
    fn drop(&mut self) {
        if self.armed {
            TransferRegistry::global().release(&self.key, &self.owner);
        }
    }
}

/// RAII guard owning a round's queued discovery tracks.
///
/// If a round exits early via `?` DB error, cancellation, or panic, `Drop` synchronously
/// releases every still-claimed `(key, owner)` from `TransferRegistry::global()` and, if
/// transfers have not yet been settled by `stop_waiting` and a Tokio runtime is active,
/// spawns best-effort cancellation for active backend transfers. Once Phase 3 releases each
/// track normally, `Drop` is a no-op.
#[cfg(feature = "server")]
struct QueuedTracksGuard {
    tracks: Vec<QueuedTrack>,
    backend: Arc<dyn soulbeet::DownloadBackend>,
    transfers_settled: bool,
}

#[cfg(feature = "server")]
impl QueuedTracksGuard {
    fn new(backend: Arc<dyn soulbeet::DownloadBackend>) -> Self {
        Self {
            tracks: Vec::new(),
            backend,
            transfers_settled: false,
        }
    }

    fn push(&mut self, track: QueuedTrack) {
        self.tracks.push(track);
    }

    fn mark_transfers_settled(&mut self) {
        self.transfers_settled = true;
    }
}

#[cfg(feature = "server")]
impl std::ops::Deref for QueuedTracksGuard {
    type Target = [QueuedTrack];

    fn deref(&self) -> &Self::Target {
        &self.tracks
    }
}

#[cfg(feature = "server")]
impl std::ops::DerefMut for QueuedTracksGuard {
    fn deref_mut(&mut self) -> &mut Self::Target {
        &mut self.tracks
    }
}

#[cfg(feature = "server")]
impl Drop for QueuedTracksGuard {
    fn drop(&mut self) {
        let registry = TransferRegistry::global();
        let mut to_cancel: Vec<(String, String)> = Vec::new();
        for qt in &mut self.tracks {
            if !qt.released {
                registry.release(&qt.key, &qt.batch.owner);
                registry.release_batch(&qt.batch.owner);
                qt.released = true;
                if !self.transfers_settled {
                    to_cancel.push((qt.key.peer.clone(), qt.transfer_id.clone()));
                    to_cancel.extend(qt.abandoned.iter().cloned());
                }
            }
        }
        if !to_cancel.is_empty() {
            if let Ok(handle) = tokio::runtime::Handle::try_current() {
                let backend = Arc::clone(&self.backend);
                handle.spawn(async move {
                    for (peer, id) in to_cancel {
                        cancel_abandoned(&backend, &peer, &id).await;
                    }
                });
            }
        }
    }
}

/// What a discovery download did, as observed in the phase 2 poll loop.
#[cfg(feature = "server")]
enum Outcome {
    Succeeded,
    /// Transfer error: worth another peer.
    Failed,
    /// Cancelled by a user or by monitor cleanup: never retried.
    Cancelled,
}

/// Whether a discovery transfer in `state` delivered its file.
#[cfg(feature = "server")]
fn succeeded(state: &shared::download::DownloadState) -> bool {
    use shared::download::DownloadState as DS;
    matches!(state, DS::Completed | DS::Imported | DS::ImportSkipped)
}

/// Settle one poll of slskd's transfer list against the tracks still pending.
///
/// `pending` and `failed` hold transfer ids. Finished transfers leave
/// `pending`; a failed one retries from the track's next-best peer, moving
/// the track's key and transfer id to it, and only lands in `failed` once
/// the track is out of peers. A cancellation is a decision rather than a
/// peer problem, so it fails without a retry: one slskd shows, and one its
/// user asked for through the transfer registry, which is cancelled here
/// unless it already finished. A track that settles without a file gives up
/// its key.
///
/// A failed transfer is cancelled when its track moves on or runs out of
/// peers (`cancel_abandoned`): one read as failed past `RETRY_PENDING_FOR`
/// may still be in slskd's own retry, and a file it fetched late would land
/// in the batch folder with nobody to import it.
///
/// A failure counts only once it has persisted for `FAILED_STATE_CONFIRM`,
/// the same window `DownloadMonitor` applies. slskd 0.26 retries failed
/// transfers itself and reports the failure in between attempts, so acting on
/// the first sighting would put a second peer on a track slskd is still
/// delivering, and the winner would be whichever finished last. At a 5s poll
/// interval this costs one extra poll.
#[cfg(feature = "server")]
async fn settle_poll(
    queued: &mut [QueuedTrack],
    downloads: &[shared::download::DownloadProgress],
    pending: &mut std::collections::HashSet<String>,
    failed: &mut std::collections::HashSet<String>,
    backend: &Arc<dyn soulbeet::DownloadBackend>,
) {
    let registry = TransferRegistry::global();
    let mut newly_done: Vec<(usize, String, Outcome)> = Vec::new();
    for (idx, qt) in queued.iter_mut().enumerate() {
        if !pending.contains(&qt.transfer_id) {
            continue;
        }
        let listed = transfer_by_id(downloads, &qt.key.peer, &qt.transfer_id);
        if registry.is_cancelled(&qt.key, &qt.batch.owner)
            && !listed.is_some_and(|dl| succeeded(&dl.state))
        {
            info!(
                "Discovery: '{}' - {} cancelled on request",
                qt.artist, qt.track
            );
            if let Err(e) = backend
                .cancel_download(&qt.key.peer, &qt.transfer_id, false)
                .await
            {
                warn!(
                    "Failed to cancel transfer {} in slskd: {}",
                    qt.transfer_id, e
                );
            }
            newly_done.push((idx, qt.transfer_id.clone(), Outcome::Cancelled));
            continue;
        }
        let Some(dl) = listed else {
            continue;
        };
        let dl = read_pending_retry(dl, &mut qt.retry_pending_since);
        if !matches!(dl.state, shared::download::DownloadState::Failed(_)) {
            qt.failing_since = None;
        }
        match &dl.state {
            state if succeeded(state) => {
                newly_done.push((idx, qt.transfer_id.clone(), Outcome::Succeeded));
            }
            shared::download::DownloadState::Failed(_) => {
                let failing_since = qt
                    .failing_since
                    .get_or_insert_with(tokio::time::Instant::now);
                if failing_since.elapsed() >= FAILED_STATE_CONFIRM {
                    newly_done.push((idx, qt.transfer_id.clone(), Outcome::Failed));
                }
            }
            shared::download::DownloadState::Cancelled => {
                newly_done.push((idx, qt.transfer_id.clone(), Outcome::Cancelled));
            }
            _ => {}
        }
    }

    for (idx, id, outcome) in newly_done {
        pending.remove(&id);
        let qt = &mut queued[idx];
        match outcome {
            // Its key stays claimed until the import is done.
            Outcome::Succeeded => {}
            Outcome::Cancelled => {
                qt.release();
                failed.insert(id);
            }
            Outcome::Failed => {
                let next = qt.pool.enqueue_next(0, backend, &qt.batch).await;
                for refused in &next.refused {
                    warn!(
                        "Discovery: '{}' - {} failover source {} refused: {}: {}",
                        qt.artist,
                        qt.track,
                        refused.candidate.source,
                        refused.failure.code.as_str(),
                        refused.failure.message
                    );
                }
                match next.queued {
                    Some((_, next)) => {
                        info!(
                            "Discovery: '{}' - {} failed from {}, retrying from {}",
                            qt.artist, qt.track, qt.key.peer, next.source
                        );
                        // The new peer serves this track under its own remote
                        // path and transfer id, so the whole identity moves at
                        // once, a cancel asked for meanwhile with it, and the
                        // fresh transfer starts with no failure recorded.
                        let dead = std::mem::replace(
                            &mut qt.key,
                            transfer_key(backend.id(), &next.source, &next.item),
                        );
                        registry.hand_over(&dead, &qt.key, &qt.batch.owner);
                        cancel_abandoned(backend, &dead.peer, &id).await;
                        qt.abandoned.push((dead.peer.clone(), id));
                        qt.transfer_id = next.id.clone();
                        qt.failing_since = None;
                        qt.retry_pending_since = None;
                        pending.insert(next.id);
                    }
                    None => {
                        cancel_abandoned(backend, &qt.key.peer, &id).await;
                        qt.release();
                        failed.insert(id);
                    }
                }
            }
        }
    }
}

/// End the wait on `queued` the way `DownloadMonitor` ends a batch: cancel
/// the transfers still in `pending`, then remove the records of this run's
/// transfers, current or failed over from, that ended without a file. Left
/// running, a late transfer would land in its batch folder after its track
/// was given up on, and nobody would import or delete it.
///
/// The removal waits for slskd to end the cancelled transfers
/// (`await_ended`). A transfer that finished before its cancel reached
/// slskd delivered its file, so it leaves `pending` and is imported like
/// the rest.
#[cfg(feature = "server")]
async fn stop_waiting(
    queued: &[QueuedTrack],
    pending: &mut std::collections::HashSet<String>,
    backend: &Arc<dyn soulbeet::DownloadBackend>,
) {
    for qt in queued.iter().filter(|qt| pending.contains(&qt.transfer_id)) {
        cancel_abandoned(backend, &qt.key.peer, &qt.transfer_id).await;
    }
    let transfers: Vec<(String, String)> = (queued.iter())
        .flat_map(|qt| {
            std::iter::once((qt.key.peer.clone(), qt.transfer_id.clone()))
                .chain(qt.abandoned.iter().cloned())
        })
        .collect();
    await_ended(backend, &transfers).await;
    let Some(listed) = remove_ended_transfers(backend, &transfers).await else {
        return;
    };
    for qt in queued {
        if transfer_by_id(&listed, &qt.key.peer, &qt.transfer_id)
            .is_some_and(|dl| succeeded(&dl.state))
        {
            pending.remove(&qt.transfer_id);
        }
    }
}

/// What a discovery run's source search for one candidate track came to.
#[cfg(feature = "server")]
#[derive(Debug)]
enum CandidateSearch {
    /// The items found, best first.
    Found(Vec<shared::download::DownloadableItem>),
    /// Nothing was found, or nothing that scored well enough.
    Missed(Failure),
    /// The search failed, which says nothing of the track.
    Failed(Failure),
}

/// Minimum group score required for discovery to accept a Soulseek search match.
/// Matches Soulbeet's automatic acquisition floor (`AUTO_SELECT_SCORE_THRESHOLD`).
#[cfg(feature = "server")]
const DISCOVERY_MIN_MATCH_SCORE: f64 = crate::core::acquire::AUTO_SELECT_SCORE_THRESHOLD;

/// Searches `searched` for `track` by `artist`, from `album`, for a discovery run of `user_id`,
/// counting in `db` the runs in a row whose search for it found nothing
/// (`discovery_search_miss`). Err is the database's text.
#[cfg(feature = "server")]
async fn search_candidate(
    db: &sqlx::SqlitePool,
    searched: &crate::core::sources::Searched,
    user_id: &str,
    artist: &str,
    track: &str,
    album: Option<&str>,
    skip_live_recordings: bool,
) -> Result<CandidateSearch, String> {
    use crate::models::discovery_search_miss::{clear_in, record_in};
    let wanted = [shared::metadata::Track {
        id: String::new(),
        title: track.to_string(),
        artist: artist.to_string(),
        album_id: None,
        album_title: album.map(str::to_string),
        release_date: None,
        duration: None,
        mbid: None,
        release_mbid: None,
        key: None,
        disc: None,
        position: None,
    }];
    let (found, skipped_live) =
        crate::core::sources::search_discovery(searched, &wanted, skip_live_recordings).await;
    if found.groups.is_empty() {
        let failure = found.failure();
        return match failure.code {
            FailureCode::SearchNoResults | FailureCode::SearchAllFiltered => {
                // A preference is reversible. Do not permanently suppress a song
                // just because we only found concert recordings this time.
                if !skipped_live {
                    record_in(db, user_id, artist, track).await?;
                }
                Ok(CandidateSearch::Missed(failure))
            }
            _ => Ok(CandidateSearch::Failed(failure)),
        };
    }

    let best_score = found
        .groups
        .iter()
        .map(|g| g.score)
        .filter(|s| s.is_finite())
        .fold(0.0_f64, f64::max);
    let qualified: Vec<shared::download::DownloadableItem> = found
        .groups
        .into_iter()
        .filter(|g| g.score >= DISCOVERY_MIN_MATCH_SCORE)
        .flat_map(|g| g.items)
        .collect();
    if !qualified.is_empty() {
        clear_in(db, user_id, artist, track).await?;
        return Ok(CandidateSearch::Found(qualified));
    }

    if !skipped_live {
        record_in(db, user_id, artist, track).await?;
    }
    Ok(CandidateSearch::Missed(Failure::new(
        FailureCode::SearchAllFiltered,
        Stage::SourceSearch,
        RetryAdvice::OtherSource,
        format!(
            "Best match scored {:.2}, below discovery floor {:.2}",
            best_score, DISCOVERY_MIN_MATCH_SCORE
        ),
    )))
}

/// Loads the canonical track keys currently present in `user`'s live Navidrome library so
/// cached discovery candidates acquired after pool generation are always skipped.
/// Logs a warning and returns an empty set if Navidrome is not configured or unreachable.
#[cfg(feature = "server")]
async fn load_live_library_keys_in(
    navidrome: &dyn crate::core::index::NavidromeOf,
    user: &UserId,
) -> std::collections::HashSet<String> {
    use crate::models::discovery_history::seen_key;

    let navi = match navidrome.navidrome_of(user).await {
        Ok(c) => c,
        Err(e) => {
            warn!(
                "Discovery live-library dedup skipped for user {} (Navidrome unavailable): {}",
                user, e
            );
            return std::collections::HashSet::new();
        }
    };
    match navi.all_songs().await {
        Ok(page) => {
            let mut keys = std::collections::HashSet::with_capacity(page.songs.len());
            for song in page.songs {
                if song.missing {
                    continue;
                }
                keys.insert(seen_key(&song.artist, &song.title));
                if let Some(main) = song.participants.artist.first() {
                    if !main.name.is_empty() && main.name != song.artist {
                        keys.insert(seen_key(&main.name, &song.title));
                    }
                }
            }
            keys
        }
        Err(e) => {
            warn!(
                "Discovery live-library dedup skipped for user {} (failed to read Navidrome songs): {}",
                user, e
            );
            std::collections::HashSet::new()
        }
    }
}

/// Builds the canonical exclusion set for a discovery download run from history,
/// disliked deletions, explicit rejections, repeated search misses (including legacy
/// pre-canonical rows), and the user's live Navidrome library.
#[cfg(feature = "server")]
async fn build_discovery_seen_set_in(
    db: &sqlx::SqlitePool,
    navidrome: &dyn crate::core::index::NavidromeOf,
    user_id: &str,
) -> Result<std::collections::HashSet<String>, Failure> {
    use crate::models::contextual::DiscoveryRejectionRow;
    use crate::models::deletion_review::DeletionReviewRow;
    use crate::models::discovery_history::{DiscoveryHistoryRow, DISCOVERY_HISTORY_COOLDOWN_DAYS};
    use crate::models::discovery_search_miss;
    use shared::recommendation::canonicalize_stored_track_key;

    let mut seen: std::collections::HashSet<String> = std::collections::HashSet::new();

    // Past discovery suggestions (permanent for removed/rejected/promoted, 90-day cooldown for
    // expired/suggested, matching `recommend::generate_in`).
    let history_keys = DiscoveryHistoryRow::active_exclusion_keys_in(
        db,
        user_id,
        DISCOVERY_HISTORY_COOLDOWN_DAYS,
    )
    .await
    .map_err(|e| run_database_failure(Stage::Input, e))?;
    info!(
        "Loaded {} tracks from discovery history",
        history_keys.len()
    );
    seen.extend(history_keys);

    // Past deletions (user doesn't want these back)
    let disliked = DeletionReviewRow::disliked_keys_in(db, user_id)
        .await
        .map_err(|e| run_database_failure(Stage::Input, e))?;
    info!("Added {} deleted tracks to exclusion set", disliked.len());
    seen.extend(disliked);

    // Explicit discovery rejections (removed staged tracks)
    let rejected = DiscoveryRejectionRow::keys_for_user_in(db, user_id)
        .await
        .map_err(|e| run_database_failure(Stage::Input, e))?;
    info!(
        "Added {} rejected discovery tracks to exclusion set",
        rejected.len()
    );
    seen.extend(rejected);

    // Tracks whose search kept finding nothing, which the engine would suggest every run
    let kept_out = discovery_search_miss::kept_out_keys_in(db, user_id)
        .await
        .map_err(|e| run_database_failure(Stage::Input, e))?;
    info!(
        "Added {} tracks never found on the network to exclusion set",
        kept_out.len()
    );
    for key in kept_out {
        for canonical in canonicalize_stored_track_key(&key) {
            seen.insert(canonical);
        }
    }

    // Live Navidrome library tracks (skips songs acquired since the cached pool was generated)
    let live_library = load_live_library_keys_in(navidrome, &UserId::new(user_id)).await;
    info!(
        "Added {} live Navidrome library tracks to exclusion set",
        live_library.len()
    );
    seen.extend(live_library);

    Ok(seen)
}

/// Decides whether a candidate batch is stale enough (over 60% skipped as already seen, or
/// zero queued after skipping seen rows) to trigger an inline recommendation regeneration so
/// profiles do not starve on leftover stale candidate rows.
#[cfg(feature = "server")]
fn should_regenerate_stale_batch(
    candidates_len: usize,
    skipped_seen: usize,
    queued_len: usize,
    remaining: usize,
    already_regenerated: bool,
) -> bool {
    if already_regenerated || candidates_len == 0 || queued_len >= remaining {
        return false;
    }
    skipped_seen * 10 > candidates_len * 6 || (queued_len == 0 && skipped_seen > 0)
}

/// Each queued singleton reserves one slot until this batch finishes. A failed
/// transfer or import leaves that slot open for the next batch.
#[cfg(feature = "server")]
struct RollingBatch {
    slots: usize,
    misses_at_start: u32,
}

#[cfg(feature = "server")]
impl RollingBatch {
    fn next(stats: &shared::navidrome::ProfileGenerationStats) -> Option<Self> {
        let slots = stats.target.saturating_sub(stats.imports_succeeded) as usize;
        (slots > 0 && stats.attempts < 3).then_some(Self {
            slots,
            misses_at_start: stats.search_misses,
        })
    }

    fn fetch_count(&self) -> u32 {
        (self.slots as u32).saturating_mul(3)
    }

    fn can_queue(&self, queued: usize) -> bool {
        queued < self.slots
    }

    // Both seen rows and genuine misses have been marked used. A page of
    // service errors alone shouldn't lead to more searches during an outage.
    fn retry_empty(&self, skipped_seen: usize, search_misses: u32) -> bool {
        skipped_seen > 0 || search_misses > self.misses_at_start
    }
}

#[cfg(feature = "server")]
pub async fn generate_discovery_playlist_internal(
    user_id: &str,
) -> Result<shared::navidrome::GenerationResult, Failure> {
    generate_discovery_playlist_for_profiles(user_id, None, true).await
}

#[cfg(feature = "server")]
pub async fn generate_discovery_playlist_for_profiles(
    user_id: &str,
    target_profiles: Option<Vec<shared::recommendation::DiscoveryProfile>>,
    include_seasonal: bool,
) -> Result<shared::navidrome::GenerationResult, Failure> {
    use crate::core::sources::Searched;
    use crate::models::discovery_candidate::DiscoveryCandidateRow;
    use crate::models::discovery_history::{seen_key, DiscoveryHistoryRow};
    use crate::services::{download_backend, DEFAULT_DOWNLOAD_BACKEND};
    use shared::navidrome::{GenerationResult, ProfileGenerationStats};

    // Acquire per-user lock to prevent concurrent generation
    let user_lock = {
        let mut locks = GENERATION_LOCKS.lock().await;
        locks
            .entry(user_id.to_string())
            .or_insert_with(|| Arc::new(Mutex::new(())))
            .clone()
    };
    let Ok(_guard) = user_lock.try_lock() else {
        return Err(generation_running());
    };

    let settings = UserSettings::get(user_id)
        .await
        .map_err(|e| run_database_failure(Stage::Input, e))?;
    if !settings.discovery_enabled {
        return Err(discovery_disabled());
    }
    let folder = Folder::get_for_user(user_id)
        .await
        .map_err(|e| run_database_failure(Stage::Input, e))?
        .ok_or_else(discovery_folder_required)?;
    let folder_id = folder.id.as_str();

    let enabled_profiles = parse_profiles(&settings.discovery_profiles);
    let selected_profiles: Vec<shared::recommendation::DiscoveryProfile> = match target_profiles {
        Some(targets) => targets
            .into_iter()
            .filter(|p| enabled_profiles.contains(p))
            .collect(),
        None => enabled_profiles,
    };
    if selected_profiles.is_empty() && !include_seasonal {
        let snapshot = {
            let mut map = crate::globals::DISCOVERY_PROGRESS.write().await;
            map.get_mut(user_id).map(|p| {
                for pp in &mut p.profiles {
                    if pp.phase == shared::navidrome::ProfilePhase::Waiting {
                        pp.phase = shared::navidrome::ProfilePhase::Skipped;
                    }
                }
                p.clone()
            })
        };
        if let Some(p) = snapshot {
            crate::events::broadcast_discovery_progress(&UserId::new(user_id), p);
        }
        return Ok(GenerationResult {
            total_imported: 0,
            profiles: Vec::new(),
        });
    }

    // Shown as the run's error, so the user sees why nothing was imported.
    if let Some(failure) = crate::importer_health::blocking_failure().await {
        return Err(failure);
    }

    let track_counts = settings.parse_track_counts();

    let backend = download_backend(None)
        .await
        .map_err(|e| e.failure(Stage::SourceSearch, e.to_string()))?;
    let searched: Searched = (DEFAULT_DOWNLOAD_BACKEND.to_string(), backend.clone());

    // Create per-profile subdirectories under Discovery/
    for profile in &selected_profiles {
        let profile_dir = folder.discovery_profile_path(&profile.to_string());
        tokio::fs::create_dir_all(&profile_dir).await.map_err(|e| {
            target_unwritable(
                &e,
                format!("Failed to create Discovery/{} dir: {}", profile, e),
            )
        })?;
    }

    // Build the canonical "already seen" exclusion set (including live Navidrome library tracks)
    let mut seen = build_discovery_seen_set_in(
        &crate::db::DB,
        &crate::core::index::ServerNavidrome,
        user_id,
    )
    .await?;

    // Pre-register any calendar-active seasonal packs that need tracks in DISCOVERY_PROGRESS so
    // the progress bar reflects remaining seasonal work even if rolling profiles are skipped.
    if include_seasonal && settings.discovery_seasonal_enabled {
        if let Ok((_, seasonal_work)) =
            collect_seasonal_work(user_id, folder_id, chrono::Utc::now()).await
        {
            register_seasonal_progress_profiles(user_id, &seasonal_work).await;
        }
    }

    let mut total_downloads = 0u32;
    let mut all_profile_stats: Vec<ProfileGenerationStats> = Vec::new();
    // Set when the importer broke during the run and stopped it.
    let mut importer_issue: Option<Failure> = None;
    // Set when the engine failed. Every profile is built from the same library read, so it
    // is not run again for later profiles, which still use the candidates they hold.
    let mut engine_issue: Option<Failure> = None;

    for profile in &selected_profiles {
        let profile_name = profile.to_string();
        let target = track_counts.get(&profile_name).copied().unwrap_or(10) as usize;

        // Account for tracks already in the playlist so regeneration fills gaps
        let existing =
            DiscoveryTrackRow::get_pending_by_folder_and_profile(folder_id, &profile_name)
                .await
                .map_err(|e| run_database_failure(Stage::Input, e))?
                .len();
        let tracks_per_profile = target.saturating_sub(existing);
        if tracks_per_profile == 0 {
            update_progress(
                user_id,
                &profile_name,
                shared::navidrome::ProfilePhase::Skipped,
                0,
                0,
            )
            .await;
            info!(
                "{}: already at target ({} pending tracks)",
                profile_name, existing
            );
            continue;
        }
        update_progress(
            user_id,
            &profile_name,
            shared::navidrome::ProfilePhase::PullingCandidates,
            0,
            0,
        )
        .await;
        info!(
            "{}: need {} more tracks ({} existing, {} target)",
            profile_name, tracks_per_profile, existing, target
        );

        let mut stats = ProfileGenerationStats {
            profile: profile_name.clone(),
            target: tracks_per_profile as u32,
            ..Default::default()
        };

        // Retry loop: keep pulling new candidates until target is met or pool is dry.
        // Each attempt searches Soulseek, downloads, and imports. Tracks that fail
        // at any stage are added to `seen` so the next attempt skips them.
        let mut regenerated = false;
        while let Some(batch) = RollingBatch::next(&stats) {
            let fetch_count = batch.fetch_count();
            let mut candidates =
                DiscoveryCandidateRow::get_unused(user_id, &profile_name, fetch_count)
                    .await
                    .map_err(|e| run_database_failure(Stage::Input, e))?;

            if candidates.is_empty() {
                if !regenerated && engine_issue.is_none() {
                    regenerated = true;
                    update_progress(
                        user_id,
                        &profile_name,
                        shared::navidrome::ProfilePhase::GeneratingRecommendations,
                        0,
                        0,
                    )
                    .await;
                    info!("No candidates for {}, running engine", profile_name);
                    match generate_recommendations_for_user(user_id, *profile).await {
                        Ok(count) => {
                            info!("Generated {} candidates for {}", count, profile_name)
                        }
                        Err(f) => {
                            warn!(
                                "{} engine failed: {}",
                                profile_name,
                                crate::core::logged(&f)
                            );
                            engine_issue = Some(f);
                            break;
                        }
                    }
                    candidates =
                        DiscoveryCandidateRow::get_unused(user_id, &profile_name, fetch_count)
                            .await
                            .map_err(|e| run_database_failure(Stage::Input, e))?;
                }
                if candidates.is_empty() {
                    info!("{}: no more candidates available", profile_name);
                    break;
                }
            }

            if let Some(failure) = crate::importer_health::blocking_failure().await {
                warn!("Discovery for {user_id} skipped: {}", failure.message);
                importer_issue = Some(failure);
                break;
            }

            // Phase 1: Search and queue downloads
            let mut queued = QueuedTracksGuard::new(Arc::clone(&backend));
            let mut batch_skipped_seen: usize = 0;

            // Stop before claiming any surplus transfers or consuming their candidates.
            for (index, candidate) in candidates.iter().enumerate() {
                if !batch.can_queue(queued.len()) {
                    break;
                }

                let key = seen_key(&candidate.artist, &candidate.track);
                if seen.contains(&key) {
                    stats.candidates_skipped_seen += 1;
                    batch_skipped_seen += 1;
                    // Used, so the next attempt draws other candidates in its place.
                    DiscoveryCandidateRow::mark_used(
                        user_id,
                        &profile_name,
                        &candidate.artist,
                        &candidate.track,
                    )
                    .await
                    .map_err(|e| run_database_failure(Stage::Input, e))?;
                    continue;
                }
                stats.candidates_tried += 1;
                update_progress(
                    user_id,
                    &profile_name,
                    shared::navidrome::ProfilePhase::SearchingSoulseek,
                    index as u32 + 1,
                    candidates.len() as u32,
                )
                .await;

                let searched_for = search_candidate(
                    &crate::db::DB,
                    &searched,
                    user_id,
                    &candidate.artist,
                    &candidate.track,
                    candidate.album.as_deref(),
                    settings.discovery_skip_live_recordings,
                )
                .await
                .map_err(|e| run_database_failure(Stage::SourceSearch, e))?;
                let mut ranked_items = match searched_for {
                    CandidateSearch::Found(items) => items,
                    CandidateSearch::Missed(failure) => {
                        info!(
                            "No results for '{}' - {}, skipping: {}",
                            candidate.artist, candidate.track, failure.message
                        );
                        stats.search_misses += 1;
                        Vec::new()
                    }
                    CandidateSearch::Failed(failure) => {
                        warn!(
                            "Search failed for '{}' - {}: {}",
                            candidate.artist,
                            candidate.track,
                            crate::core::logged(&failure)
                        );
                        stats.search_errors += 1;
                        Vec::new()
                    }
                };
                if ranked_items.is_empty() {
                    seen.insert(key.clone());
                    DiscoveryCandidateRow::mark_used(
                        user_id,
                        &profile_name,
                        &candidate.artist,
                        &candidate.track,
                    )
                    .await
                    .map_err(|e| run_database_failure(Stage::SourceSearch, e))?;
                    continue;
                }
                stats.search_hits += 1;

                // Keep the sources this track is allowed to try: the one
                // enqueued here plus the alternates phase 2 fails over to.
                ranked_items.truncate(failover::MAX_SOURCES_PER_TRACK);
                let track_batch = BatchRef::new(
                    TransferOwner {
                        user_id: UserId::new(user_id),
                        batch_id: uuid::Uuid::new_v4().to_string(),
                    },
                    format!("{} - {}", candidate.artist, candidate.track),
                    std::path::PathBuf::from(folder.discovery_profile_path(&profile_name)),
                    soulbeet::ImportMode::Singleton,
                    searched.0.clone(),
                );
                // Discovery watches its own transfers, so nothing may join it.
                track_batch.inbox.close();
                let mut downloaded = false;
                for (attempt_idx, item) in ranked_items.iter().enumerate() {
                    let transfer = transfer_key(backend.id(), &item.source, &item.id);
                    let claim = TransferRegistry::global()
                        .claim(std::slice::from_ref(&transfer), &track_batch);
                    if claim.claimed.is_empty() {
                        info!(
                            "Download source {} skipped for '{}' - {}: {}",
                            attempt_idx + 1,
                            candidate.artist,
                            candidate.track,
                            held_failure(&claim, &track_batch).message
                        );
                        stats.downloads_failed += 1;
                        continue;
                    }
                    let mut claim_guard =
                        PendingClaimGuard::new(transfer.clone(), track_batch.owner.clone());
                    // Discovery keeps no ledger, so nothing reads its request back.
                    let request = backend.new_request();
                    let download_results =
                        match enqueue_claimed(&backend, vec![item.clone()], &track_batch, &request)
                            .await
                        {
                            Ok(r) => r,
                            Err(e) => {
                                if attempt_idx + 1 < ranked_items.len() {
                                    info!(
                                        "Download source {} failed for '{}' - {}, trying next: {}",
                                        attempt_idx + 1,
                                        candidate.artist,
                                        candidate.track,
                                        e
                                    );
                                } else {
                                    warn!(
                                        "Download failed for '{}' - {} (all sources exhausted): {}",
                                        candidate.artist, candidate.track, e
                                    );
                                }
                                stats.downloads_failed += 1;
                                continue;
                            }
                        };

                    if let Some(dl) = download_results
                        .iter()
                        .find(|dl| dl.status == shared::download::EnqueueStatus::Enqueued)
                    {
                        stats.downloads_queued += 1;
                        seen.insert(key.clone());
                        claim_guard.disarm();
                        queued.push(QueuedTrack {
                            artist: candidate.artist.clone(),
                            track: candidate.track.clone(),
                            album: candidate.album.clone(),
                            transfer_id: dl.id.clone(),
                            key: transfer,
                            batch: track_batch.clone(),
                            failing_since: None,
                            retry_pending_since: None,
                            // Start the pool at the source that actually
                            // enqueued: earlier entries were already tried and
                            // rejected in this loop, and must not be retried.
                            pool: SourcePool::single(ranked_items[attempt_idx..].to_vec()),
                            abandoned: Vec::new(),
                            reason_json: None,
                            culture_bucket: None,
                            expected_duration_s: item.duration,
                            released: false,
                        });
                        DiscoveryCandidateRow::mark_used(
                            user_id,
                            &profile_name,
                            &candidate.artist,
                            &candidate.track,
                        )
                        .await
                        .map_err(|e| run_database_failure(Stage::Enqueue, e))?;
                        downloaded = true;
                        break;
                    }
                    // This source refused the file in its response
                    stats.downloads_failed += 1;
                    if attempt_idx + 1 < ranked_items.len() {
                        info!(
                            "Download source {} refused '{}' - {} ({}), trying next",
                            attempt_idx + 1,
                            candidate.artist,
                            candidate.track,
                            not_enqueued_failure(&download_results).message
                        );
                    }
                }
                if !downloaded {
                    seen.insert(key.clone());
                    DiscoveryCandidateRow::mark_used(
                        user_id,
                        &profile_name,
                        &candidate.artist,
                        &candidate.track,
                    )
                    .await
                    .map_err(|e| run_database_failure(Stage::Enqueue, e))?;
                }
            }

            if should_regenerate_stale_batch(
                candidates.len(),
                batch_skipped_seen,
                queued.len(),
                batch.slots,
                regenerated,
            ) && engine_issue.is_none()
            {
                regenerated = true;
                update_progress(
                    user_id,
                    &profile_name,
                    shared::navidrome::ProfilePhase::GeneratingRecommendations,
                    0,
                    0,
                )
                .await;
                info!(
                    "{}: {}/{} candidates skipped as seen (queued {}/{}), regenerating pool inline",
                    profile_name,
                    batch_skipped_seen,
                    candidates.len(),
                    queued.len(),
                    batch.slots
                );
                match generate_recommendations_for_user(user_id, *profile).await {
                    Ok(count) => {
                        info!("Regenerated {} fresh candidates for {}", count, profile_name)
                    }
                    Err(f) => {
                        warn!(
                            "{} inline engine refresh failed: {}",
                            profile_name,
                            crate::core::logged(&f)
                        );
                        engine_issue = Some(f);
                    }
                }
                if queued.is_empty() {
                    if engine_issue.is_some() {
                        break;
                    }
                    // Retry immediately with the freshly generated pool without burning an attempt.
                    continue;
                }
            }

            stats.attempts += 1;
            if queued.is_empty() {
                if batch.retry_empty(batch_skipped_seen, stats.search_misses) {
                    continue;
                }
                break;
            }

            // Phase 2: Wait for downloads to complete, then move to Discovery/
            info!(
                "{}: {} downloads queued, waiting for completion (attempt {})...",
                profile_name,
                queued.len(),
                stats.attempts,
            );
            let download_base = crate::config::CONFIG.download_path().clone();

            // Poll slskd until all queued downloads are complete (or timeout after 10 min).
            // Note: This 10-minute timeout starts from enqueue, not from transfer start.
            // A slow peer (3 min queue wait + 8 min transfer) could exceed it. This is
            // acceptable because: (1) discovery tracks are single songs, not albums,
            // (2) most Soulseek transfers start quickly, and (3) timed-out tracks are
            // recorded in stats and their transfers cancelled (`stop_waiting`).
            let wait_start = tokio::time::Instant::now();
            let max_wait = tokio::time::Duration::from_secs(600);
            let mut pending_ids: std::collections::HashSet<String> =
                queued.iter().map(|q| q.transfer_id.clone()).collect();
            let mut failed_ids: std::collections::HashSet<String> =
                std::collections::HashSet::new();

            while !pending_ids.is_empty() && wait_start.elapsed() < max_wait {
                tokio::time::sleep(tokio::time::Duration::from_secs(5)).await;
                let completed = (queued.len() as u32)
                    .saturating_sub(pending_ids.len() as u32 + failed_ids.len() as u32);
                update_progress(
                    user_id,
                    &profile_name,
                    shared::navidrome::ProfilePhase::Downloading,
                    completed,
                    queued.len() as u32,
                )
                .await;

                // Only the peers this batch is waiting on: the full list
                // carries slskd's entire retained history (#78). Rebuilt each
                // pass so a failover's new peer is included.
                let mut sources: Vec<String> = Vec::new();
                for track in queued.iter() {
                    if !sources.contains(&track.key.peer) {
                        sources.push(track.key.peer.clone());
                    }
                }

                let downloads = match backend.get_downloads_for(&sources).await {
                    Ok(d) => d,
                    Err(_) => continue,
                };

                settle_poll(
                    &mut queued,
                    &downloads,
                    &mut pending_ids,
                    &mut failed_ids,
                    &backend,
                )
                .await;
            }
            stop_waiting(&queued, &mut pending_ids, &backend).await;
            queued.mark_transfers_settled();

            stats.downloads_timed_out += pending_ids.len() as u32;
            stats.downloads_failed += failed_ids.len() as u32;
            stats.downloads_completed += queued
                .len()
                .saturating_sub(pending_ids.len())
                .saturating_sub(failed_ids.len()) as u32;
            if !pending_ids.is_empty() {
                warn!(
                    "{}: {} downloads didn't complete within timeout",
                    profile_name,
                    pending_ids.len()
                );
            }
            if !failed_ids.is_empty() {
                warn!(
                    "{}: {} downloads failed in slskd",
                    profile_name,
                    failed_ids.len()
                );
            }

            // Phase 3: Import completed files into Discovery/{profile}/ via beets and record in DB
            let profile_path = folder.discovery_profile_path(&profile_name);
            let discovery_target = std::path::PathBuf::from(&profile_path);

            // Skip both timed-out and slskd-failed downloads
            let skip_ids: std::collections::HashSet<&String> =
                pending_ids.iter().chain(failed_ids.iter()).collect();

            let importable_count = queued
                .iter()
                .filter(|q| !skip_ids.contains(&q.transfer_id))
                .count() as u32;
            let mut import_idx = 0u32;
            for qt in queued.iter_mut() {
                if skip_ids.contains(&qt.transfer_id) {
                    qt.release();
                    continue;
                }
                import_idx += 1;
                update_progress(
                    user_id,
                    &profile_name,
                    shared::navidrome::ProfilePhase::Importing,
                    import_idx,
                    importable_count,
                )
                .await;

                let resolved = crate::server_fns::download::process::resolve_on_disk(
                    &qt.key.filename,
                    &download_base,
                    Some(&qt.batch.destination),
                    &std::sync::Mutex::new(std::collections::HashSet::new()),
                )
                .await;
                let src = match resolved {
                    Ok(p) => p,
                    Err(_) => {
                        warn!(
                            "Could not find downloaded file for '{}' - {} (slskd: {})",
                            qt.artist, qt.track, qt.key.filename
                        );
                        qt.release();
                        stats.imports_file_missing += 1;
                        continue;
                    }
                };
                let _ = backend
                    .cancel_download(&qt.key.peer, &qt.transfer_id, true)
                    .await;

                let verify_path = src.clone();
                let expected_duration_s = qt.expected_duration_s;
                let verified = tokio::task::spawn_blocking(move || {
                    soulbeet::verify_downloaded_audio(
                        &verify_path,
                        soulbeet::VerifyPolicy::Standard,
                        expected_duration_s,
                    )
                })
                .await;
                match verified {
                    Ok(Ok(_)) => {}
                    Ok(Err(failure)) => {
                        warn!(
                            "Post-download verification failed for '{}' - {} ({}): {}",
                            qt.artist,
                            qt.track,
                            failure.code.as_str(),
                            failure.message
                        );
                        discard_download(&src, &download_base).await;
                        qt.release();
                        stats.imports_failed += 1;
                        continue;
                    }
                    Err(join_err) => {
                        warn!(
                            "Post-download verification task failed for '{}' - {}: {}",
                            qt.artist, qt.track, join_err
                        );
                        discard_download(&src, &download_base).await;
                        qt.release();
                        stats.imports_failed += 1;
                        continue;
                    }
                }

                let outcome = IMPORT_QUEUE
                    .submit(ImportJob {
                        stamps: None,
                        sources: vec![src.clone()],
                        files: vec![src.clone()],
                        target: discovery_target.clone(),
                        mode: soulbeet::ImportMode::Singleton,
                        owner: None,
                        snapshot_target: true,
                        cleanup_root: Some(download_base.clone()),
                        choice: soulbeet::DriverChoice::Auto,
                        choices: None,
                        // Discovery's staging keeps its own rules (section 13).
                        duplicates: Duplicates::AsConfigured,
                        last_run: None,
                        automatic_runs: Default::default(),
                        placement: soulbeet::ImportPlacement::CopyOnly,
                    })
                    .await
                    .wait()
                    .await;
                qt.release();
                let result = &outcome.result;
                match classify_discovery(&result.outcome) {
                    DiscoveryImport::Imported => {
                        info!(
                            "Imported '{}' - {} into Discovery/{}",
                            qt.artist, qt.track, profile_name
                        );
                    }
                    DiscoveryImport::Permanent => {
                        warn!("Beets skipped '{}' - {}: {result}", qt.artist, qt.track);
                        stats.imports_skipped += 1;
                        discard_download(&src, &download_base).await;
                        // A duplicate is a permanent condition: the library
                        // already holds this track, so suggesting it again
                        // would download it again. Only genuine failures
                        // stay eligible for rediscovery.
                        DiscoveryHistoryRow::record(user_id, &qt.artist, &qt.track, &profile_name)
                            .await
                            .map_err(|e| run_database_failure(Stage::Import, e))?;
                        continue;
                    }
                    DiscoveryImport::Failed => {
                        warn!(
                            "Beets import failed for '{}' - {}: {result}",
                            qt.artist, qt.track
                        );
                        stats.imports_failed += 1;
                        discard_download(&src, &download_base).await;
                        continue;
                    }
                }

                let imported_paths = imported_destination_paths(&discovery_target, &outcome);
                if imported_paths.is_empty() {
                    warn!(
                        "Could not find imported file for '{}' - {} in {}",
                        qt.artist, qt.track, profile_path
                    );
                    stats.imports_file_missing += 1;
                    continue;
                }
                for dest in imported_paths {
                    DiscoveryTrackRow::create(
                        None,
                        &qt.track,
                        &qt.artist,
                        qt.album.as_deref().unwrap_or(""),
                        &dest.to_string_lossy(),
                        folder_id,
                        &profile_name,
                    )
                    .await
                    .map_err(|e| run_database_failure(Stage::Import, e))?;
                }
                // Recorded here, not at enqueue: discovery history is the
                // permanent exclusion set, and a track killed by a bad peer
                // must stay available to suggest again.
                DiscoveryHistoryRow::record(user_id, &qt.artist, &qt.track, &profile_name)
                    .await
                    .map_err(|e| run_database_failure(Stage::Import, e))?;
                stats.imports_succeeded += 1;
            }

            if RollingBatch::next(&stats).is_some() {
                info!(
                    "{}: {}/{} tracks after attempt {}, retrying with more candidates...",
                    profile_name,
                    stats.imports_succeeded,
                    stats.target,
                    stats.attempts
                );
            }
        } // end retry loop

        info!(
            "{}: {} tracks imported to Discovery/",
            profile_name, stats.imports_succeeded
        );

        if importer_issue.is_none() {
            update_progress(
                user_id,
                &profile_name,
                shared::navidrome::ProfilePhase::Done,
                stats.imports_succeeded,
                stats.target,
            )
            .await;
        }

        total_downloads += stats.imports_succeeded;
        all_profile_stats.push(stats);
    }

    // Also build/top-up any calendar-active seasonal packs (e.g. Winter Holiday / Christmas)
    // as part of the same discovery run before scanning and reconciling playlists.
    // Re-read discovery_seasonal_enabled in case the user toggled it off mid-run.
    if include_seasonal {
        let seasonal_still_enabled = UserSettings::get(user_id)
            .await
            .is_ok_and(|s| s.discovery_enabled && s.discovery_seasonal_enabled)
            && !engine_issue
                .as_ref()
                .is_some_and(|e| e.code == FailureCode::NoListeningData);
        if importer_issue.is_none() && seasonal_still_enabled {
            match generate_seasonal_packs_unlocked(user_id, &settings, &folder, &backend, &searched)
                .await
            {
                Ok(seasonal_imported) => {
                    if seasonal_imported > 0 {
                        info!(
                            "Discovery: imported {} seasonal tracks for user {}",
                            seasonal_imported, user_id
                        );
                        total_downloads += seasonal_imported;
                    }
                }
                Err(f) if f.code == FailureCode::ImporterBroken => {
                    importer_issue = Some(f);
                }
                Err(f) => {
                    warn!(
                        "Seasonal pack generation failed during discovery run for user {}: {}",
                        user_id,
                        crate::core::logged(&f)
                    );
                }
            }
        } else if !seasonal_still_enabled {
            // Transition any seasonal entries pre-registered before a mid-run toggle to Skipped.
            let snapshot = {
                let mut map = crate::globals::DISCOVERY_PROGRESS.write().await;
                map.get_mut(user_id).map(|p| {
                    for pp in &mut p.profiles {
                        if pp.phase == shared::navidrome::ProfilePhase::Waiting {
                            pp.phase = shared::navidrome::ProfilePhase::Skipped;
                        }
                    }
                    p.clone()
                })
            };
            if let Some(p) = snapshot {
                crate::events::broadcast_discovery_progress(&UserId::new(user_id), p);
            }
        }
    }

    UserSettings::update_discovery_last_generated(user_id)
        .await
        .map_err(|e| run_database_failure(Stage::Import, e))?;

    // Trigger a Navidrome scan then wait for it to finish so playlists can be created.
    if total_downloads > 0 {
        scan_reconcile_after_imports(user_id, total_downloads).await;
        crate::events::notify_user(
            &UserId::new(user_id),
            &[
                shared::events::StateDomain::Discovery,
                shared::events::StateDomain::Mixes,
                shared::events::StateDomain::Playlists,
                shared::events::StateDomain::Library,
            ],
            None,
            None,
        );
    } else if let Ok(live_settings) = UserSettings::get(user_id).await {
        if live_settings.discovery_enabled {
            let mut needs_reconcile = false;
            for profile in parse_profiles(&live_settings.discovery_profiles) {
                let profile_name = profile.name();
                let has_playlist_id = UserSettings::get_playlist_id_for_profile(
                    &live_settings.discovery_navidrome_playlist_id,
                    profile_name,
                )
                .is_some();
                if !has_playlist_id {
                    let pending_count =
                        DiscoveryTrackRow::get_pending_by_folder_and_profile(folder_id, profile_name)
                            .await
                            .map(|v| v.len())
                            .unwrap_or(0);
                    if pending_count > 0 {
                        needs_reconcile = true;
                        break;
                    }
                }
            }
            if needs_reconcile {
                if let Err(e) = reconcile_discovery_playlists(user_id).await {
                    warn!(
                        "Playlist reconciliation after zero-import generation failed: {}",
                        e
                    );
                } else {
                    crate::events::notify_user(
                        &UserId::new(user_id),
                        &[
                            shared::events::StateDomain::Discovery,
                            shared::events::StateDomain::Mixes,
                            shared::events::StateDomain::Playlists,
                        ],
                        None,
                        None,
                    );
                }
            }
        }
    }

    run_outcome(
        GenerationResult {
            total_imported: total_downloads,
            profiles: all_profile_stats,
        },
        importer_issue,
        engine_issue,
    )
}

/// Triggers a Navidrome scan after `imported` discovery tracks are staged, reconciles their
/// Navidrome `song_id`s in SQLite, and reconciles rolling + seasonal Navidrome smart playlists.
#[cfg(feature = "server")]
async fn scan_reconcile_after_imports(user_id: &str, imported: u32) {
    if imported == 0 {
        return;
    }
    if let Ok(navi) = crate::services::navidrome_client_for_user(user_id).await {
        let navidrome = crate::core::index::ServerNavidrome;
        let user = UserId::new(user_id);
        if scan_imports(&crate::db::DB, &navidrome, &user, &navi, imported).await {
            crate::core::catalog::invalidate_user_catalog_cache(user_id);
            match DiscoveryTrackRow::pending_for_user_in(&crate::db::DB, user_id).await {
                Ok(mut pending) if !pending.is_empty() => {
                    match crate::core::catalog::fetch_all_songs_native(&navi).await {
                        Ok(library) => {
                            let reconciled =
                                crate::core::contextual::reconcile_discovery_song_ids_in(
                                    &crate::db::DB,
                                    &library,
                                    crate::config::CONFIG.navidrome_music_path(),
                                    &mut pending,
                                )
                                .await;
                            if reconciled > 0 {
                                info!(
                                    "Reconciled {} discovery track song_ids after scan for user {}",
                                    reconciled, user_id
                                );
                            }
                        }
                        Err(e) => warn!(
                            "Failed to fetch Navidrome library to reconcile discovery song_ids for user {}: {}",
                            user_id, e
                        ),
                    }
                }
                Ok(_) => {}
                Err(e) => warn!(
                    "Failed to load pending discovery tracks for song_id reconciliation (user {}): {}",
                    user_id, e
                ),
            }
            if let Err(e) = reconcile_discovery_playlists(user_id).await {
                warn!("Playlist reconciliation after generation failed: {}", e);
            }
        }
    }
}

/// Acquires `user_id`'s discovery generation lock, claims `DISCOVERY_PROGRESS` cleanly when
/// seasonal work is needed, builds/tops up any calendar-active seasonal mixes (staging under
/// `Discovery/Seasonal/<slug>/`), and triggers a Navidrome scan and seasonal smart playlist
/// reconciliation if any tracks were imported.
#[cfg(feature = "server")]
pub async fn generate_seasonal_packs_for_user(user_id: &str) -> Result<u32, Failure> {
    generate_seasonal_packs_scoped(user_id, None)
        .await
        .map(|outcome| outcome.total_imported)
}

/// Scoped variant of `generate_seasonal_packs_for_user` that only refills calendar-active
/// seasonal packs whose slug is in `slugs` and whose pending count is below `target_tracks`.
#[cfg(feature = "server")]
pub(crate) async fn generate_seasonal_pack_for_slugs(
    user_id: &str,
    slugs: &std::collections::HashSet<String>,
) -> Result<SeasonalGenerationOutcome, Failure> {
    if slugs.is_empty() {
        return Ok(SeasonalGenerationOutcome::default());
    }
    generate_seasonal_packs_scoped(user_id, Some(slugs)).await
}

#[cfg(feature = "server")]
async fn generate_seasonal_packs_scoped(
    user_id: &str,
    slug_filter: Option<&std::collections::HashSet<String>>,
) -> Result<SeasonalGenerationOutcome, Failure> {
    use crate::core::sources::Searched;
    use crate::services::{download_backend, DEFAULT_DOWNLOAD_BACKEND};
    use futures::FutureExt;
    use shared::navidrome::{GenerationResult, GenerationStatus, ProfilePhase, ProfileProgress};

    let settings = UserSettings::get(user_id)
        .await
        .map_err(|e| run_database_failure(Stage::Input, e))?;
    if !settings.discovery_enabled {
        return Err(discovery_disabled());
    }
    if !settings.discovery_seasonal_enabled {
        return Err(crate::core::discovery::seasonal_disabled());
    }
    let folder = Folder::get_for_user(user_id)
        .await
        .map_err(|e| run_database_failure(Stage::Input, e))?
        .ok_or_else(discovery_folder_required)?;

    if let Some(failure) = crate::importer_health::blocking_failure().await {
        return Err(failure);
    }

    let now = chrono::Utc::now();
    let (stored_culture, work) =
        collect_seasonal_work_for_slugs_in(&crate::db::DB, user_id, &folder.id, now, slug_filter)
            .await?;
    if work.is_empty() || !automatic_discovery_ready(user_id, DiscoveryStart::Automatic).await {
        return Ok(SeasonalGenerationOutcome::default());
    }

    let backend = download_backend(None)
        .await
        .map_err(|e| e.failure(Stage::SourceSearch, e.to_string()))?;
    let searched: Searched = (DEFAULT_DOWNLOAD_BACKEND.to_string(), backend.clone());

    let initial_profiles: Vec<ProfileProgress> = work
        .iter()
        .map(|(def, _, needed)| ProfileProgress {
            profile: seasonal_progress_label(def),
            phase: ProfilePhase::Waiting,
            current: 0,
            total: *needed as u32,
        })
        .collect();
    let progress = DiscoveryProgress {
        status: GenerationStatus::Running,
        profiles: initial_profiles,
        started_at: Some(chrono::Utc::now().to_rfc3339()),
        ..Default::default()
    };
    let claimed_started_at = progress.started_at.clone();
    let prev_progress = {
        let mut map = crate::globals::DISCOVERY_PROGRESS.write().await;
        let prev = map.get(user_id).cloned();
        claim_run(&mut map, user_id, progress.clone())?;
        prev
    };

    let user_lock = {
        let mut locks = GENERATION_LOCKS.lock().await;
        locks
            .entry(user_id.to_string())
            .or_insert_with(|| Arc::new(Mutex::new(())))
            .clone()
    };
    let Ok(guard) = user_lock.try_lock() else {
        let mut map = crate::globals::DISCOVERY_PROGRESS.write().await;
        if map
            .get(user_id)
            .and_then(|p| p.started_at.as_deref())
            == claimed_started_at.as_deref()
        {
            match prev_progress {
                Some(prev) => {
                    map.insert(user_id.to_string(), prev);
                }
                None => {
                    map.remove(user_id);
                }
            }
        }
        return Err(generation_running());
    };

    let u = UserId::new(user_id);
    crate::events::broadcast_discovery_progress(&u, progress);
    crate::events::notify_user(&u, &[shared::events::StateDomain::Mixes], None, None);

    let seasonal_outcome = {
        let _guard = guard;
        std::panic::AssertUnwindSafe(async {
            let gen = generate_seasonal_packs_with_work(
                user_id,
                &settings,
                &folder,
                &backend,
                &searched,
                now,
                stored_culture,
                work,
            )
            .await?;
            if gen.total_imported > 0 {
                scan_reconcile_after_imports(user_id, gen.total_imported).await;
                crate::events::notify_user(
                    &UserId::new(user_id),
                    &[
                        shared::events::StateDomain::Library,
                        shared::events::StateDomain::Mixes,
                    ],
                    None,
                    None,
                );
            }
            Ok::<_, Failure>(gen)
        })
        .catch_unwind()
        .await
    };

    let (progress_outcome, return_result) = match seasonal_outcome {
        Ok(Ok(gen)) => {
            let gen_result = GenerationResult {
                total_imported: gen.total_imported,
                profiles: Vec::new(),
            };
            (Ok(Ok(gen_result)), Ok(gen))
        }
        Ok(Err(e)) => (Ok(Err(e.clone())), Err(e)),
        Err(panic_payload) => (
            Err(panic_payload),
            Err(Failure::new(
                FailureCode::ServerRestarted,
                Stage::Playlist,
                RetryAdvice::SameSourceLater,
                "Discovery generation stopped unexpectedly",
            )),
        ),
    };

    let (finalized, queued) = finalize_progress_and_drain(user_id, progress_outcome).await;
    broadcast_finalized_progress(user_id, finalized);
    if !queued.is_empty() {
        start_targeted_rolling_generation(user_id, queued).await;
    }
    return_result
}

/// Builds and downloads candidates for every calendar-active seasonal mix whose pending
/// `pack_slug` count is below `target_tracks`. Caller must hold `GENERATION_LOCKS` for `user_id`.
#[cfg(feature = "server")]
async fn generate_seasonal_packs_unlocked(
    user_id: &str,
    settings: &UserSettings,
    folder: &Folder,
    backend: &Arc<dyn soulbeet::DownloadBackend>,
    searched: &crate::core::sources::Searched,
) -> Result<u32, Failure> {
    let now = chrono::Utc::now();
    let (stored_culture, work) = collect_seasonal_work(user_id, &folder.id, now).await?;
    if work.is_empty() {
        return Ok(0);
    }
    generate_seasonal_packs_with_work(
        user_id,
        settings,
        folder,
        backend,
        searched,
        now,
        stored_culture,
        work,
    )
    .await
    .map(|outcome| outcome.total_imported)
}

#[cfg(feature = "server")]
#[allow(clippy::too_many_arguments)]
async fn generate_seasonal_packs_with_work(
    user_id: &str,
    settings: &UserSettings,
    folder: &Folder,
    backend: &Arc<dyn soulbeet::DownloadBackend>,
    searched: &crate::core::sources::Searched,
    now: chrono::DateTime<chrono::Utc>,
    stored_culture: shared::recommendation::UserCultureProfile,
    work: Vec<SeasonalWorkItem>,
) -> Result<SeasonalGenerationOutcome, Failure> {
    use chrono::Datelike;
    use shared::recommendation::{
        ArtistRef, CandidateSet, CultureSteering, DiscoveryProfile, TrackRef, UserCultureProfile,
        UserMusicProfile,
    };
    use soulbeet::engine::contextual::{
        infer_culture_profile, ContextSpec, ContextualCandidateGenerator, ListenBrainzPlaylistPool,
    };
    use soulbeet::knowledge::metabrainz::MetaBrainzKnowledge;
    use soulbeet::listenbrainz::labs::LabsClient;
    use soulbeet::musicbrainz::MusicBrainzProvider;
    use soulbeet::CandidateGenerator;

    use crate::models::contextual::{
        ContextualMixStateRow, DiscoveryRejectionRow, UserCultureProfileRow,
    };
    use crate::models::deletion_review::DeletionReviewRow;
    use crate::models::discovery_history::{seen_key, DiscoveryHistoryRow};
    use crate::models::discovery_playlist::DiscoveryTrackContext;
    use crate::models::discovery_search_miss;

    register_seasonal_progress_profiles(user_id, &work).await;

    // Set up MetaBrainz knowledge + ListenBrainz community playlist pool + MusicBrainz fallback.
    let services = crate::core::recommend::DiscoveryServices::live();
    let plan = crate::core::recommend::plan_for(settings);
    let (listenbrainz, _) =
        crate::core::recommend::listenbrainz_for(&services, plan.listenbrainz_token)
            .await
            .map_err(|e| {
                Failure::new(
                    FailureCode::MetadataUnavailable,
                    Stage::Input,
                    RetryAdvice::SameSourceLater,
                    e.to_string(),
                )
            })?;
    let labs = LabsClient::new(&services.hosts.labs, services.metabrainz_pace).map_err(|e| {
        Failure::new(
            FailureCode::MetadataUnavailable,
            Stage::Input,
            RetryAdvice::NotRetryable,
            e.to_string(),
        )
    })?;
    let knowledge = Arc::new(MetaBrainzKnowledge::new(
        listenbrainz.clone(),
        labs,
        services.musicbrainz.clone(),
        services.cache.clone(),
    ));
    let pool = Arc::new(ListenBrainzPlaylistPool::new(listenbrainz));
    let metadata: Arc<dyn soulbeet::MetadataProvider> = Arc::new(MusicBrainzProvider::new());

    // A failed library read must not turn a seasonal refill into an unfiltered download.
    let navi = crate::services::navidrome_client_for_user(user_id)
        .await
        .map_err(|e| e.failure(Stage::Input, e.to_string()))?;
    let exclusions = crate::core::recommend::CoreTasteExclusions::load_in(&crate::db::DB, user_id)
        .await
        .map_err(|e| run_database_failure(Stage::Input, e))?;
    let filtered = soulbeet::history::navidrome::read(&navi)
        .await
        .map_err(|e| crate::core::recommend::library_failure(e).1)?
        .exclude_from_core_taste(|song| exclusions.matches_song(song));
    let histories: Vec<Arc<dyn soulbeet::ListeningHistory>> = vec![Arc::new(filtered)];
    let mut profile: UserMusicProfile =
        soulbeet::engine::build_profile(&histories, knowledge.as_ref())
            .await
            .profile;
    if !profile.has_seeds() && plan.listenbrainz_user.is_none() {
        return Err(crate::core::recommend::no_listening_data());
    }

    // Never re-download tracks already pending in discovery, or kept and not scanned yet.
    if let (Ok(pending_all), Ok(kept)) = (
        DiscoveryTrackRow::pending_for_user_in(&crate::db::DB, user_id).await,
        crate::core::discovery::kept_this_season_in(&crate::db::DB, user_id, now).await,
    ) {
        for dt in pending_all.into_iter().chain(kept) {
            profile.known.add_track(&TrackRef {
                is_live: false,
                artist: ArtistRef {
                    name: dt.artist,
                    mbid: None,
                },
                title: dt.title,
                album: Some(dt.album),
                mbid: None,
            });
        }
    }

    // Auto-infer and persist culture profile when the user has no saved row yet.
    let culture: UserCultureProfile = match UserCultureProfileRow::get_in(&crate::db::DB, user_id)
        .await
    {
        Ok(Some(existing)) => existing,
        Ok(None) => {
            let inferred = infer_culture_profile(&profile, knowledge.as_ref(), None, Vec::new(), 0.45)
                .await;
            match UserCultureProfileRow::insert_if_missing_in(&crate::db::DB, user_id, &inferred)
                .await
            {
                Ok(saved) => saved,
                Err(e) => {
                    warn!(
                        "Could not persist inferred culture profile for user {}: {}",
                        user_id, e
                    );
                    inferred
                }
            }
        }
        Err(e) => {
            warn!(
                "Could not load culture profile for user {}: {}",
                user_id, e
            );
            stored_culture
        }
    };

    // Exclusions: explicit rejections, deleted tracks, search-miss kept-out tracks, and owned library.
    let mut rejected_keys = DiscoveryRejectionRow::keys_for_user_in(&crate::db::DB, user_id)
        .await
        .map_err(|e| run_database_failure(Stage::Input, e))?;
    let mut tried_keys: std::collections::HashSet<String> =
        profile.known.track_keys.iter().cloned().collect();
    if let Ok(disliked) = DeletionReviewRow::disliked_keys(user_id).await {
        tried_keys.extend(disliked);
    }
    if let Ok(kept_out) = discovery_search_miss::kept_out_keys(user_id).await {
        for k in kept_out {
            for canonical in shared::recommendation::canonicalize_stored_track_key(&k) {
                tried_keys.insert(canonical);
            }
        }
    }

    let download_base = crate::config::CONFIG.download_path().clone();
    let mut total_seasonal_imported = 0u32;
    let mut per_slug_imported: HashMap<String, u32> = HashMap::new();

    for (def, state, needed) in work {
        if let Some(failure) = crate::importer_health::blocking_failure().await {
            warn!(
                "Seasonal pack '{}' for {} skipped: {}",
                def.slug, user_id, failure.message
            );
            return Err(failure);
        }

        let seasonal_dir = std::path::Path::new(&folder.discovery_path())
            .join("Seasonal")
            .join(&def.slug);
        tokio::fs::create_dir_all(&seasonal_dir).await.map_err(|e| {
            target_unwritable(
                &e,
                format!("Failed to create Discovery/Seasonal/{} dir: {}", def.slug, e),
            )
        })?;

        let steering = state
            .as_ref()
            .map(|s| CultureSteering::parse(&s.steering))
            .unwrap_or_default();
        let seasonal_expires_at = def
            .calendar_window
            .as_ref()
            .and_then(|w| w.cycle_dates(now.year(), now.month(), now.day()))
            .map(|(_, _, exp)| exp);

        let progress_label = seasonal_progress_label(&def);
        upsert_progress(
            user_id,
            &progress_label,
            shared::navidrome::ProfilePhase::GeneratingRecommendations,
            0,
            needed as u32,
        )
        .await;

        let overfetch_target = needed.saturating_mul(3).max(def.target_tracks as usize);
        let generator = ContextualCandidateGenerator::new(
            ContextSpec {
                definition: def.clone(),
                culture: culture.clone(),
                steering,
                target_count: overfetch_target,
            },
            knowledge.clone(),
            Some(pool.clone()),
            rejected_keys.clone(),
        )
        .with_metadata(metadata.clone());

        let config = settings.profile_config(DiscoveryProfile::Balanced);
        let output = generator.generate(&profile, &config).await;
        let mut candidates = output.candidates.into_vec();
        candidates.sort_by(|a, b| {
            b.score
                .partial_cmp(&a.score)
                .unwrap_or(std::cmp::Ordering::Equal)
                .then_with(|| a.artist.cmp(&b.artist))
                .then_with(|| a.track.cmp(&b.track))
        });

        if candidates.is_empty() {
            info!(
                "Seasonal pack '{}': generator returned 0 candidates for user {}",
                def.slug, user_id
            );
            per_slug_imported.insert(def.slug.clone(), 0);
            upsert_progress(
                user_id,
                &progress_label,
                shared::navidrome::ProfilePhase::Done,
                0,
                needed as u32,
            )
            .await;
            continue;
        }

        info!(
            "Seasonal pack '{}': {} candidates ready, need {} tracks for user {}",
            def.slug,
            candidates.len(),
            needed,
            user_id
        );

        let profile_label = format!("Seasonal:{}", def.slug);
        let mut pack_imported = 0usize;
        let mut invalidated = false;
        let mut cand_cursor = 0usize;
        let mut searched_count = 0u32;

        for round in 0..2u32 {
            let remaining = needed.saturating_sub(pack_imported);
            if invalidated || remaining == 0 || cand_cursor >= candidates.len() {
                break;
            }
            if let Some(failure) = crate::importer_health::blocking_failure().await {
                return Err(failure);
            }

            let queue_target = remaining + remaining.div_ceil(2);
            let mut queued = QueuedTracksGuard::new(Arc::clone(backend));

            while cand_cursor < candidates.len() && queued.len() < queue_target {
                let candidate = &candidates[cand_cursor];
                cand_cursor += 1;

                let key = seen_key(&candidate.artist, &candidate.track);
                if tried_keys.contains(&key) || rejected_keys.contains(&key) {
                    continue;
                }

                searched_count += 1;
                upsert_progress(
                    user_id,
                    &progress_label,
                    shared::navidrome::ProfilePhase::SearchingSoulseek,
                    searched_count,
                    candidates.len() as u32,
                )
                .await;

                let searched_for = search_candidate(
                    &crate::db::DB,
                    searched,
                    user_id,
                    &candidate.artist,
                    &candidate.track,
                    candidate.album.as_deref(),
                    settings.discovery_skip_live_recordings,
                )
                .await
                .map_err(|e| run_database_failure(Stage::SourceSearch, e))?;

                let mut ranked_items = match searched_for {
                    CandidateSearch::Found(items) => items,
                    CandidateSearch::Missed(_) | CandidateSearch::Failed(_) => {
                        tried_keys.insert(key);
                        continue;
                    }
                };
                if ranked_items.is_empty() {
                    tried_keys.insert(key);
                    continue;
                }

                ranked_items.truncate(failover::MAX_SOURCES_PER_TRACK);
                let track_batch = BatchRef::new(
                    TransferOwner {
                        user_id: UserId::new(user_id),
                        batch_id: uuid::Uuid::new_v4().to_string(),
                    },
                    format!("{} - {}", candidate.artist, candidate.track),
                    seasonal_dir.clone(),
                    soulbeet::ImportMode::Singleton,
                    searched.0.clone(),
                );
                track_batch.inbox.close();

                let reason_json = candidate
                    .reason
                    .as_ref()
                    .and_then(|r| serde_json::to_string(r).ok());
                let culture_bucket = candidate.culture_bucket.map(|b| b.as_str().to_string());

                let mut enqueued = false;
                for item in &ranked_items {
                    let transfer = transfer_key(backend.id(), &item.source, &item.id);
                    let claim = TransferRegistry::global()
                        .claim(std::slice::from_ref(&transfer), &track_batch);
                    if claim.claimed.is_empty() {
                        continue;
                    }
                    let mut claim_guard =
                        PendingClaimGuard::new(transfer.clone(), track_batch.owner.clone());
                    let request = backend.new_request();
                    let download_results =
                        match enqueue_claimed(backend, vec![item.clone()], &track_batch, &request)
                            .await
                        {
                            Ok(r) => r,
                            Err(_) => continue,
                        };
                    if let Some(dl) = download_results
                        .iter()
                        .find(|dl| dl.status == shared::download::EnqueueStatus::Enqueued)
                    {
                        tried_keys.insert(key.clone());
                        let attempt_idx = ranked_items
                            .iter()
                            .position(|i| i.source == item.source && i.id == item.id)
                            .unwrap_or(0);
                        claim_guard.disarm();
                        queued.push(QueuedTrack {
                            artist: candidate.artist.clone(),
                            track: candidate.track.clone(),
                            album: candidate.album.clone(),
                            transfer_id: dl.id.clone(),
                            key: transfer,
                            batch: track_batch.clone(),
                            failing_since: None,
                            retry_pending_since: None,
                            pool: SourcePool::single(ranked_items[attempt_idx..].to_vec()),
                            abandoned: Vec::new(),
                            reason_json: reason_json.clone(),
                            culture_bucket: culture_bucket.clone(),
                            expected_duration_s: item.duration,
                            released: false,
                        });
                        enqueued = true;
                        break;
                    }
                }
                if !enqueued {
                    tried_keys.insert(key);
                }
            }

            if queued.is_empty() {
                break;
            }

            info!(
                "Seasonal pack '{}': {} downloads queued (round {}), waiting for completion...",
                def.slug,
                queued.len(),
                round + 1
            );

            let wait_start = tokio::time::Instant::now();
            let max_wait = tokio::time::Duration::from_secs(600);
            let mut pending_ids: std::collections::HashSet<String> =
                queued.iter().map(|q| q.transfer_id.clone()).collect();
            let mut failed_ids: std::collections::HashSet<String> =
                std::collections::HashSet::new();

            upsert_progress(
                user_id,
                &progress_label,
                shared::navidrome::ProfilePhase::Downloading,
                0,
                queued.len() as u32,
            )
            .await;

            while !pending_ids.is_empty() && wait_start.elapsed() < max_wait {
                tokio::time::sleep(tokio::time::Duration::from_secs(5)).await;
                let completed = (queued.len() as u32)
                    .saturating_sub(pending_ids.len() as u32 + failed_ids.len() as u32);
                upsert_progress(
                    user_id,
                    &progress_label,
                    shared::navidrome::ProfilePhase::Downloading,
                    completed,
                    queued.len() as u32,
                )
                .await;
                let mut sources: Vec<String> = Vec::new();
                for track in queued.iter() {
                    if !sources.contains(&track.key.peer) {
                        sources.push(track.key.peer.clone());
                    }
                }
                let downloads = match backend.get_downloads_for(&sources).await {
                    Ok(d) => d,
                    Err(_) => continue,
                };
                settle_poll(
                    &mut queued,
                    &downloads,
                    &mut pending_ids,
                    &mut failed_ids,
                    backend,
                )
                .await;
            }
            stop_waiting(&queued, &mut pending_ids, backend).await;
            queued.mark_transfers_settled();

            let skip_ids: std::collections::HashSet<&String> =
                pending_ids.iter().chain(failed_ids.iter()).collect();
            let importable_count = queued
                .iter()
                .filter(|q| !skip_ids.contains(&q.transfer_id))
                .count()
                .min(needed.saturating_sub(pack_imported)) as u32;
            let mut import_idx = 0u32;

            for qt in queued.iter_mut() {
                if skip_ids.contains(&qt.transfer_id) {
                    qt.release();
                    continue;
                }
                if invalidated || pack_imported >= needed {
                    if let Ok(src) = crate::server_fns::download::process::resolve_on_disk(
                        &qt.key.filename,
                        &download_base,
                        Some(&qt.batch.destination),
                        &std::sync::Mutex::new(std::collections::HashSet::new()),
                    )
                    .await
                    {
                        let _ = backend
                            .cancel_download(&qt.key.peer, &qt.transfer_id, true)
                            .await;
                        discard_download(&src, &download_base).await;
                    }
                    qt.release();
                    continue;
                }
                import_idx += 1;
                upsert_progress(
                    user_id,
                    &progress_label,
                    shared::navidrome::ProfilePhase::Importing,
                    import_idx,
                    importable_count,
                )
                .await;
                let resolved = crate::server_fns::download::process::resolve_on_disk(
                    &qt.key.filename,
                    &download_base,
                    Some(&qt.batch.destination),
                    &std::sync::Mutex::new(std::collections::HashSet::new()),
                )
                .await;
                let src = match resolved {
                    Ok(p) => p,
                    Err(_) => {
                        qt.release();
                        continue;
                    }
                };
                let _ = backend
                    .cancel_download(&qt.key.peer, &qt.transfer_id, true)
                    .await;

                let verify_path = src.clone();
                let expected_duration_s = qt.expected_duration_s;
                let verified = tokio::task::spawn_blocking(move || {
                    soulbeet::verify_downloaded_audio(
                        &verify_path,
                        soulbeet::VerifyPolicy::Standard,
                        expected_duration_s,
                    )
                })
                .await;
                match verified {
                    Ok(Ok(_)) => {}
                    Ok(Err(failure)) => {
                        warn!(
                            "Seasonal post-download verification failed for '{}' - {} ({}): {}",
                            qt.artist,
                            qt.track,
                            failure.code.as_str(),
                            failure.message
                        );
                        discard_download(&src, &download_base).await;
                        qt.release();
                        continue;
                    }
                    Err(join_err) => {
                        warn!(
                            "Seasonal post-download verification task failed for '{}' - {}: {}",
                            qt.artist, qt.track, join_err
                        );
                        discard_download(&src, &download_base).await;
                        qt.release();
                        continue;
                    }
                }

                let Some(mix_guard) =
                    crate::core::contextual::lock_seasonal_import(&crate::db::DB, user_id, &def)
                        .await
                        .map_err(|e| run_database_failure(Stage::Import, e))?
                else {
                    invalidated = true;
                    discard_download(&src, &download_base).await;
                    qt.release();
                    continue;
                };
                let outcome = IMPORT_QUEUE
                    .submit(ImportJob {
                        stamps: None,
                        sources: vec![src.clone()],
                        files: vec![src.clone()],
                        target: seasonal_dir.clone(),
                        mode: soulbeet::ImportMode::Singleton,
                        owner: None,
                        snapshot_target: true,
                        cleanup_root: Some(download_base.clone()),
                        choice: soulbeet::DriverChoice::Auto,
                        choices: None,
                        duplicates: Duplicates::AsConfigured,
                        last_run: None,
                        automatic_runs: Default::default(),
                        placement: soulbeet::ImportPlacement::CopyOnly,
                    })
                    .await
                    .wait()
                    .await;
                qt.release();

                match classify_discovery(&outcome.result.outcome) {
                    DiscoveryImport::Imported => {
                        info!(
                            "Imported seasonal '{}' - {} into Discovery/Seasonal/{}",
                            qt.artist, qt.track, def.slug
                        );
                    }
                    DiscoveryImport::Permanent | DiscoveryImport::Failed => {
                        warn!(
                            "Seasonal beets import skipped/failed for '{}' - {}: {}",
                            qt.artist, qt.track, outcome.result
                        );
                        discard_download(&src, &download_base).await;
                        continue;
                    }
                }

                let imported_paths = imported_destination_paths(&seasonal_dir, &outcome);
                if imported_paths.is_empty() {
                    continue;
                }
                for dest in imported_paths {
                    DiscoveryTrackRow::create_with_context(
                        None,
                        &qt.track,
                        &qt.artist,
                        qt.album.as_deref().unwrap_or(""),
                        &dest.to_string_lossy(),
                        &folder.id,
                        &profile_label,
                        DiscoveryTrackContext {
                            exclude_from_core_taste: def.exclude_from_core_taste,
                            reason_json: qt.reason_json.as_deref(),
                            culture_bucket: qt.culture_bucket.as_deref(),
                            pack_slug: Some(def.slug.as_str()),
                        },
                    )
                    .await
                    .map_err(|e| run_database_failure(Stage::Import, e))?;
                }
                if pack_imported == 0 {
                    if let Err(e) = ContextualMixStateRow::record_generation_in(
                        &crate::db::DB,
                        user_id,
                        &def.slug,
                        seasonal_expires_at.as_deref(),
                    )
                    .await
                    {
                        warn!(
                            "Could not record seasonal mix '{}' for {user_id}: {e}",
                            def.slug
                        );
                    }
                }
                drop(mix_guard);
                let _ =
                    DiscoveryHistoryRow::record(user_id, &qt.artist, &qt.track, &profile_label)
                        .await;
                rejected_keys.insert(CandidateSet::key(&qt.artist, &qt.track));
                pack_imported += 1;
                total_seasonal_imported += 1;
            }
        }

        upsert_progress(
            user_id,
            &progress_label,
            shared::navidrome::ProfilePhase::Done,
            pack_imported as u32,
            needed as u32,
        )
        .await;

        if !invalidated {
            per_slug_imported.insert(def.slug.clone(), pack_imported as u32);
        }
    }

    Ok(SeasonalGenerationOutcome {
        total_imported: total_seasonal_imported,
        per_slug_imported,
    })
}

/// What a run returns once its imports are scanned. A broken importer fails it even after
/// imports, since the user must fix it. A failed engine fails it only when nothing was
/// imported, so a run that imported tracks still reports them.
#[cfg(feature = "server")]
fn run_outcome(
    result: shared::navidrome::GenerationResult,
    importer_issue: Option<Failure>,
    engine_issue: Option<Failure>,
) -> Result<shared::navidrome::GenerationResult, Failure> {
    if let Some(issue) = importer_issue {
        return Err(issue);
    }
    match engine_issue {
        Some(issue) if result.total_imported == 0 => Err(issue),
        _ => Ok(result),
    }
}

/// Destination file paths produced by an `ImportQueue` discovery import.
/// Prefers the paths reported directly by `ImportOutcome::Imported` so re-imports or
/// in-place replacements are not missed by directory snapshot diffing, falling back to
/// `outcome.new_files` when the importer reported no items.
#[cfg(feature = "server")]
fn imported_destination_paths(
    target: &std::path::Path,
    outcome: &crate::import_queue::JobOutcome,
) -> Vec<std::path::PathBuf> {
    if let soulbeet::ImportOutcome::Imported { items, .. } = &outcome.result.outcome {
        let reported: Vec<std::path::PathBuf> = items
            .iter()
            .filter(|item| !item.path.as_os_str().is_empty())
            .map(|item| {
                if item.path.is_absolute() {
                    item.path.clone()
                } else {
                    target.join(&item.path)
                }
            })
            .collect();
        if !reported.is_empty() {
            return reported;
        }
    }
    outcome
        .new_files
        .iter()
        .map(|rel| {
            if rel.is_absolute() {
                rel.clone()
            } else {
                target.join(rel)
            }
        })
        .collect()
}

/// True when `status` reflects a finished Navidrome scan.
///
/// When a pre-scan baseline `before` was observed from Navidrome, compares strictly
/// on Navidrome's own clock (`status.last_scan > prev`) so cross-host clock skew
/// cannot cause false timeouts. Falls back to `triggered_at` (floored to whole
/// seconds) only when no pre-scan baseline was available.
#[cfg(feature = "server")]
fn scan_completed_after_trigger(
    status: &soulbeet::navidrome::models::ScanStatus,
    before: Option<chrono::DateTime<chrono::Utc>>,
    triggered_at: chrono::DateTime<chrono::Utc>,
) -> bool {
    if status.scanning {
        return false;
    }
    match before {
        Some(prev) => status.last_scan > prev,
        None => {
            let triggered_floor =
                chrono::DateTime::from_timestamp(triggered_at.timestamp(), 0).unwrap_or(triggered_at);
            status.last_scan >= triggered_floor
        }
    }
}

/// Starts a Navidrome scan of `imported` new tracks for `user`, whose client
/// is `navi`, with scan::start_scan_for and the linked accounts `navidrome`
/// gives, and waits up to two minutes for it to complete cleanly. Returns
/// `true` only when the triggered scan finished without error.
#[cfg(feature = "server")]
async fn scan_imports(
    db: &sqlx::SqlitePool,
    navidrome: &dyn crate::core::index::NavidromeOf,
    user: &UserId,
    navi: &Arc<soulbeet::navidrome::NavidromeClient>,
    imported: u32,
) -> bool {
    scan_imports_with_poll(
        db,
        navidrome,
        user,
        navi,
        imported,
        tokio::time::Duration::from_secs(3),
        40,
    )
    .await
}

#[cfg(feature = "server")]
async fn scan_imports_with_poll(
    db: &sqlx::SqlitePool,
    navidrome: &dyn crate::core::index::NavidromeOf,
    user: &UserId,
    navi: &Arc<soulbeet::navidrome::NavidromeClient>,
    imported: u32,
    poll_interval: tokio::time::Duration,
    max_polls: u32,
) -> bool {
    use crate::core::scan::{start_scan_for, ScanStart, SCAN_ROLES};

    let before = match navi.get_scan_status().await {
        Ok(status) => Some(status.last_scan),
        Err(e) => {
            warn!("Failed to read initial Navidrome scan status before triggering scan: {e}");
            None
        }
    };
    let triggered_at = chrono::Utc::now();
    match start_scan_for(db, navidrome, &SCAN_ROLES, user, navi).await {
        Ok(ScanStart::Started) => {}
        Ok(ScanStart::NoAccount) => {
            debug!(
                "No Navidrome account linked to Soulbeet may start a scan: {imported} discovery imports appear at Navidrome's next own scan"
            );
            return false;
        }
        Err(e) => {
            warn!("Failed to trigger Navidrome scan: {}", e);
            return false;
        }
    }
    info!(
        "Triggered Navidrome library scan after {} discovery imports",
        imported
    );
    let mut consecutive_errors: u32 = 0;
    for _ in 0..max_polls {
        tokio::time::sleep(poll_interval).await;
        match navi.get_scan_status().await {
            Ok(status) if scan_completed_after_trigger(&status, before, triggered_at) => {
                if !status.error.is_empty() {
                    warn!("Navidrome scan reported an error: {}", status.error);
                    return false;
                }
                info!("Navidrome scan ended after {} items", status.count);
                return true;
            }
            Ok(_) => {
                consecutive_errors = 0;
                continue;
            }
            Err(e) => {
                consecutive_errors += 1;
                warn!(
                    "Failed to poll Navidrome scan status after triggering scan ({consecutive_errors}/3): {e}"
                );
                if consecutive_errors >= 3 {
                    return false;
                }
            }
        }
    }
    warn!("Timed out waiting for Navidrome scan to finish after {imported} discovery imports");
    false
}

/// Create or update smart playlists in Navidrome for each discovery profile.
///
/// Uses Navidrome's native API to create smart playlists of the songs in this
/// user's Discovery/{profile}/ directory, in its library. The playlist
/// auto-updates as Navidrome scans new files. Owned by the authenticated user.
#[cfg(feature = "server")]
pub async fn reconcile_discovery_playlists(user_id: &str) -> Result<(), String> {
    let user = UserId::new(user_id);
    let music_path = crate::config::CONFIG.navidrome_music_path();
    reconcile_in(
        &crate::db::DB,
        &crate::core::index::ServerNavidrome,
        music_path,
        &user,
    )
    .await?;

    Ok(())
}

/// reconcile_discovery_playlists on `db` and `navidrome`, `music_path` the root of Navidrome's
/// default library here (NAVIDROME_MUSIC_PATH). Each playlist is changed in place, so its id
/// stays the one clients hold. The error names every profile that failed.
#[cfg(feature = "server")]
pub(crate) async fn reconcile_in(
    db: &sqlx::SqlitePool,
    navidrome: &dyn crate::core::index::NavidromeOf,
    music_path: Option<&std::path::Path>,
    user: &UserId,
) -> Result<(), String> {
    use crate::core::playlists::{discovery_key, lock};

    let user_id = user.to_string();
    // Taken before the settings are read, so a run waiting for it reads the ids the other stored.
    let _reconciling = lock(&discovery_key(&user_id)).await;
    let now = chrono::Utc::now();
    let settings = UserSettings::get_in(db, &user_id).await?;
    if !settings.discovery_enabled {
        // Even with Discovery off, retry cleanup of any disabled/empty seasonal Navidrome
        // smart playlists (zero Navidrome calls when none are stored).
        if crate::core::contextual::has_stored_seasonal_playlist_ids_in(db, &user_id)
            .await
            .unwrap_or(false)
        {
            if let Ok(navi) = navidrome.navidrome_of(user).await {
                if let Err(e) =
                    crate::core::contextual::cleanup_stale_seasonal_playlists_in(
                        db,
                        &navi,
                        &user_id,
                        now,
                    )
                    .await
                {
                    warn!(
                        "Failed to clean up stale seasonal playlists for user {}: {}",
                        user_id, e
                    );
                }
            }
        }
        return Ok(());
    }
    let Some(folder) = Folder::get_for_user_in(db, &user_id).await? else {
        if crate::core::contextual::has_stored_seasonal_playlist_ids_in(db, &user_id)
            .await
            .unwrap_or(false)
        {
            if let Ok(navi) = navidrome.navidrome_of(user).await {
                let _ = crate::core::contextual::cleanup_stale_seasonal_playlists_in(
                    db, &navi, &user_id, now,
                )
                .await;
            }
        }
        return Ok(());
    };

    let pending = DiscoveryTrackRow::get_pending_by_folder_in(db, &folder.id).await?;
    let mut selected_profiles = parse_profiles(&settings.discovery_profiles);
    selected_profiles.retain(|profile| {
        pending
            .iter()
            .any(|track| track.pack_slug.is_none() && track.profile == profile.name())
    });
    let needs_seasonal = (settings.discovery_seasonal_enabled
        && (pending.iter().any(DiscoveryTrack::is_seasonal)
            || !crate::core::discovery::kept_this_season_in(db, &user_id, now)
                .await?
                .is_empty()))
        || crate::core::contextual::has_stored_seasonal_playlist_ids_in(db, &user_id).await?;
    if selected_profiles.is_empty() && !needs_seasonal {
        return Ok(());
    }

    let navi = match navidrome.navidrome_of(user).await {
        Ok(c) => c,
        Err(e) => {
            info!(
                "Playlist reconciliation skipped (no Navidrome client): {}",
                e
            );
            return Ok(());
        }
    };

    // Found before any playlist is touched, so an unknown place leaves them as they are.
    let discovery = crate::core::discovery::discovery_place_in(db, &navi, music_path, &folder)
        .await
        .map_err(|f| crate::core::logged(&f))?;
    let Some(discovery) = discovery else {
        if crate::core::contextual::has_stored_seasonal_playlist_ids_in(db, &user_id)
            .await
            .unwrap_or(false)
        {
            let _ = crate::core::contextual::cleanup_stale_seasonal_playlists_in(
                db, &navi, &user_id, now,
            )
            .await;
        }
        info!(
            "Playlist reconciliation skipped: no Navidrome library Soulbeet knows holds {}",
            folder.discovery_path()
        );
        return Ok(());
    };

    let rolling_result = reconcile_rolling_profiles_unlocked(
        db,
        &navi,
        &user_id,
        &settings,
        &discovery,
        &selected_profiles,
    )
    .await;

    // Reconcile active seasonal packs and clean up expired seasonal playlists under the same
    // per-user `discovery_key` lock so concurrent runs never create duplicate seasonal playlists.
    if let Err(e) = crate::core::contextual::reconcile_seasonal_playlists_in(
        db,
        &navi,
        &user_id,
        &discovery,
        now,
    )
    .await
    {
        warn!(
            "Failed to reconcile seasonal playlists for user {}: {}",
            user_id, e
        );
    }

    rolling_result
}

/// Reconciles Navidrome smart playlists for the given rolling `profiles` while the caller already
/// holds `lock(&discovery_key(user_id))`. Persists any newly created playlist IDs in
/// `user_settings.discovery_navidrome_playlist_id`.
#[cfg(feature = "server")]
pub(crate) async fn reconcile_rolling_profiles_unlocked(
    db: &sqlx::SqlitePool,
    navi: &soulbeet::navidrome::NavidromeClient,
    user_id: &str,
    settings: &UserSettings,
    discovery: &crate::core::library::NavidromePlace,
    profiles: &[shared::recommendation::DiscoveryProfile],
) -> Result<(), String> {
    let mut failed = Vec::new();

    for profile in profiles {
        let profile_name = profile.to_string();
        let stored_id = UserSettings::get_playlist_id_for_profile(
            &settings.discovery_navidrome_playlist_id,
            &profile_name,
        );

        let playlist_name = UserSettings::get_playlist_name_for_profile(
            &settings.discovery_playlist_name,
            &profile_name,
        );

        let place = discovery.child(&profile_name);
        let comment = format!("Soulbeet discovery ({})", profile_name);

        let reconciled = reconcile_playlist(
            navi,
            stored_id.as_deref(),
            &playlist_name,
            &comment,
            &place,
        )
        .await;
        match reconciled {
            Ok(Reconciled::Created(playlist_id)) => {
                if let Err(e) = UserSettings::update_discovery_playlist_id_in(
                    db,
                    user_id,
                    &profile_name,
                    &playlist_id,
                )
                .await
                {
                    // An id not stored makes the next run create the playlist again.
                    let undone = match navi.delete_smart_playlist(&playlist_id).await {
                        Ok(()) => "deleted".to_string(),
                        Err(d) => format!("left in Navidrome: {d}"),
                    };
                    failed.push(format!(
                        "{profile_name}: id {playlist_id} not saved ({e}), playlist {undone}"
                    ));
                    continue;
                }
                info!(
                    "Created smart playlist '{}' (library {}, path filter: {}) for user {}",
                    playlist_name,
                    place.library_id,
                    place.song_prefix(),
                    user_id
                );
            }
            Ok(Reconciled::Updated) => info!(
                "Updated smart playlist '{}' (library {}, path filter: {}) for user {}",
                playlist_name,
                place.library_id,
                place.song_prefix(),
                user_id
            ),
            Ok(Reconciled::Unchanged) => {}
            Err(e) => {
                warn!(
                    "Failed to reconcile smart playlist '{}': {}",
                    playlist_name, e
                );
                failed.push(format!("{profile_name}: {e}"));
            }
        }
    }

    if failed.is_empty() {
        Ok(())
    } else {
        Err(failed.join("; "))
    }
}

/// What reconcile did to one profile's smart playlist.
#[cfg(feature = "server")]
enum Reconciled {
    /// Navidrome had none by the stored id, or none was stored: made with this id.
    Created(String),
    Updated,
    Unchanged,
}

/// Brings the smart playlist stored as `stored_id` to `name` and the rules of the songs in
/// `place`, in place, so its id, comment and public flag stay. A playlist is made only when Navidrome says it
/// has none by that id: after a failed lookup the old one may still be there and would be left
/// beside the new one.
#[cfg(feature = "server")]
async fn reconcile_playlist(
    navi: &soulbeet::navidrome::NavidromeClient,
    stored_id: Option<&str>,
    name: &str,
    comment: &str,
    place: &crate::core::library::NavidromePlace,
) -> Result<Reconciled, String> {
    use soulbeet::navidrome::{filepath_rules, SmartPlaylistChange};

    let rules = filepath_rules(place.library_id, &place.song_prefix());
    let existing = match stored_id {
        Some(id) => navi.get_native_playlist(id).await.map_err(|e| e.to_string())?,
        None => None,
    };
    let Some(playlist) = existing else {
        let id = navi
            .create_smart_playlist(name, comment, &rules)
            .await
            .map_err(|e| e.to_string())?;
        return Ok(Reconciled::Created(id));
    };
    if !playlist.is_smart() || !playlist.owner_name.eq_ignore_ascii_case(navi.username()) {
        return Err("The stored playlist is no longer this listener's smart playlist".into());
    }
    let change = SmartPlaylistChange {
        name: (playlist.name != name).then_some(name),
        rules: (playlist.rules.as_ref() != Some(&rules)).then_some(&rules),
    };
    if change.name.is_none() && change.rules.is_none() {
        return Ok(Reconciled::Unchanged);
    }
    navi.update_smart_playlist(&playlist.id, &change)
        .await
        .map_err(|e| e.to_string())?;
    Ok(Reconciled::Updated)
}

#[post("/api/discovery/generate-recommendations", auth: AuthSession)]
pub async fn generate_recommendations() -> Result<u32, ServerFnError> {
    generate_recommendations_internal(&auth.0.user_id)
        .await
        .map_err(failure_error)
}

/// How a discovery import counts. Config and runtime failures must not land
/// in the history, or the track could never be suggested again.
#[cfg(feature = "server")]
#[derive(Debug, PartialEq)]
enum DiscoveryImport {
    Imported,
    /// The library cannot take this track: recorded so it is not suggested again.
    Permanent,
    Failed,
}

#[cfg(feature = "server")]
fn classify_discovery(outcome: &soulbeet::ImportOutcome) -> DiscoveryImport {
    use soulbeet::{ImportOutcome, SkipReason};
    match outcome {
        ImportOutcome::Imported { .. } => DiscoveryImport::Imported,
        ImportOutcome::Skipped(
            SkipReason::NoMatch { .. } | SkipReason::AlreadyInLibrary { .. },
        ) => DiscoveryImport::Permanent,
        ImportOutcome::Skipped(SkipReason::NothingToImport)
        | ImportOutcome::LookupFailed { .. }
        | ImportOutcome::Failed { .. }
        | ImportOutcome::TimedOut { .. }
        | ImportOutcome::Refused { .. } => DiscoveryImport::Failed,
    }
}

/// Deletes a download discovery could not import (it has no retry) and
/// prunes the folder it leaves empty, logging what it could not delete.
#[cfg(feature = "server")]
async fn discard_download(src: &std::path::Path, download_base: &std::path::Path) {
    let files = [src.to_path_buf()];
    for (path, e) in crate::core::acquire::discard_files(&files, download_base).await {
        tracing::warn!(
            "Could not delete the discovery download {}: {e}",
            path.display()
        );
    }
}

/// Every discovery profile's candidates for the user, from one profile build.
#[cfg(feature = "server")]
pub async fn generate_recommendations_internal(user_id: &str) -> Result<u32, Failure> {
    use crate::core::index::ServerNavidrome;
    use crate::core::recommend::{generate_in, DiscoveryServices};
    use shared::recommendation::DiscoveryProfile;

    let user = UserId::new(user_id);
    let count = generate_in(
        &crate::db::DB,
        &ServerNavidrome,
        &DiscoveryServices::live(),
        &user,
        &DiscoveryProfile::ALL,
    )
    .await?;
    crate::events::notify_user(
        &user,
        &[
            shared::events::StateDomain::Discovery,
            shared::events::StateDomain::Mixes,
        ],
        None,
        None,
    );
    Ok(count)
}

#[cfg(feature = "server")]
pub async fn generate_recommendations_for_user(
    user_id: &str,
    discovery_profile: shared::recommendation::DiscoveryProfile,
) -> Result<u32, Failure> {
    use crate::core::index::ServerNavidrome;
    use crate::core::recommend::{generate_in, DiscoveryServices};

    let user = UserId::new(user_id);
    let count = generate_in(
        &crate::db::DB,
        &ServerNavidrome,
        &DiscoveryServices::live(),
        &user,
        &[discovery_profile],
    )
    .await?;
    crate::events::notify_user(
        &user,
        &[
            shared::events::StateDomain::Discovery,
            shared::events::StateDomain::Mixes,
        ],
        None,
        None,
    );
    Ok(count)
}

#[get("/api/discovery/report", auth: AuthSession)]
pub async fn get_engine_report() -> Result<String, ServerFnError> {
    #[cfg(feature = "server")]
    {
        use crate::models::engine_report::EngineReportRow;
        // Try new history table first, fall back to legacy user_profiles.last_report
        let rows = EngineReportRow::get_history(&auth.0.user_id, 1)
            .await
            .map_err(server_error)?;
        if let Some(row) = rows.into_iter().next() {
            let report: shared::recommendation::EngineReport =
                serde_json::from_str(&row.report_json).map_err(|e| server_error(e.to_string()))?;
            return Ok(report.to_text());
        }
        // Legacy fallback
        use crate::models::user_profile::UserProfileRow;
        let report_json = UserProfileRow::get_report(&auth.0.user_id)
            .await
            .map_err(server_error)?;
        match report_json {
            Some(json) => {
                let report: shared::recommendation::EngineReport =
                    serde_json::from_str(&json).map_err(|e| server_error(e.to_string()))?;
                Ok(report.to_text())
            }
            None => Ok("No engine report available. Run discovery generation first.".to_string()),
        }
    }
    #[cfg(not(feature = "server"))]
    Ok(String::new())
}

#[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
pub struct ReportEntry {
    pub profile: String,
    pub candidate_count: u32,
    pub created_at: String,
    pub text: String,
}

#[get("/api/discovery/reports", auth: AuthSession)]
pub async fn get_engine_reports() -> Result<Vec<ReportEntry>, ServerFnError> {
    #[cfg(feature = "server")]
    {
        use crate::models::engine_report::EngineReportRow;
        let rows = EngineReportRow::get_history(&auth.0.user_id, 30)
            .await
            .map_err(server_error)?;
        let mut entries = Vec::new();
        for row in rows {
            let text = match serde_json::from_str::<shared::recommendation::EngineReport>(
                &row.report_json,
            ) {
                Ok(report) => report.to_text(),
                Err(_) => "Failed to parse report".to_string(),
            };
            entries.push(ReportEntry {
                profile: row.profile,
                candidate_count: row.candidate_count as u32,
                created_at: row.created_at,
                text,
            });
        }
        Ok(entries)
    }
    #[cfg(not(feature = "server"))]
    Ok(Vec::new())
}

#[cfg(all(test, feature = "server"))]
mod tests {
    use super::{
        run_database_failure, run_outcome, scan_completed_after_trigger, scan_imports,
        scan_imports_with_poll, search_candidate, settle_poll,
        stop_waiting, CandidateSearch, QueuedTrack, FAILED_STATE_CONFIRM,
    };
    use crate::core::discovery::{
        discovery_disabled, discovery_folder_required, generation_running,
    };
    use crate::core::sources::Searched;
    use crate::models::discovery_history::seen_key;
    use crate::models::discovery_search_miss::{
        kept_out_keys_in, record_in, SEARCH_MISSES_KEPT_OUT,
    };
    use crate::security::SEEDED_ADMIN_ID;
    use crate::server_fns::download::enqueue::transfer_key;
    use crate::server_fns::download::failover::SourcePool;
    use crate::server_fns::download::monitor::{CANCEL_SETTLE, RETRY_PENDING_FOR};
    use crate::server_fns::download::test_support::{
        batch, group, item, search_result, transfer, Cancel, ScriptedOutcome, StubBackend,
    };
    use crate::transfer_registry::TransferRegistry;
    use shared::download::{DownloadProgress, DownloadState, DownloadableItem, SearchState};
    use shared::failure::{Failure, FailureCode, RetryAdvice, Stage, UserActionCode};
    use soulbeet::error::SoulseekError;
    use soulbeet::DownloadBackend;
    use std::collections::HashSet;
    use std::sync::Arc;

    fn searched(stub: &Arc<StubBackend>) -> Searched {
        (stub.id().to_string(), stub.clone())
    }

    async fn kept_out(db: &sqlx::SqlitePool) -> HashSet<String> {
        kept_out_keys_in(db, SEEDED_ADMIN_ID).await.unwrap()
    }

    /// The Soulseek server drops every search for MGMT's Kids, wildcards included.
    #[tokio::test]
    async fn a_track_whose_search_keeps_finding_nothing_is_kept_out_but_not_for_a_failed_one() {
        let db = crate::db::test_db::migrated().await;
        let stub = StubBackend::new(vec![]);
        stub.script_polls(vec![Err(SoulseekError::SearchGone {
            body: String::new(),
        })]);
        let failed = search_candidate(
            &db,
            &searched(&stub),
            SEEDED_ADMIN_ID,
            "MGMT",
            "Kids",
            None,
            false,
        )
        .await
        .unwrap();
        assert!(
            matches!(&failed, CandidateSearch::Failed(f) if f.code == FailureCode::SearchLost),
            "{failed:?}"
        );
        for _ in 1..SEARCH_MISSES_KEPT_OUT {
            record_in(&db, SEEDED_ADMIN_ID, "MGMT", "Kids")
                .await
                .unwrap();
        }
        assert!(kept_out(&db).await.is_empty(), "the failed search counted");

        stub.script_polls(vec![Ok(search_result(
            "search",
            SearchState::Completed,
            vec![],
        ))]);
        let missed = search_candidate(
            &db,
            &searched(&stub),
            SEEDED_ADMIN_ID,
            "MGMT",
            "Kids",
            None,
            false,
        )
        .await
        .unwrap();
        assert!(
            matches!(&missed, CandidateSearch::Missed(f) if f.code == FailureCode::SearchNoResults),
            "{missed:?}"
        );
        assert_eq!(
            kept_out(&db).await,
            HashSet::from([seen_key("MGMT", "Kids")])
        );
    }

    #[tokio::test]
    async fn skipping_the_only_live_result_does_not_count_as_a_permanent_search_miss() {
        let db = crate::db::test_db::migrated().await;
        for _ in 1..SEARCH_MISSES_KEPT_OUT {
            record_in(&db, SEEDED_ADMIN_ID, "MGMT", "Kids")
                .await
                .unwrap();
        }
        let stub = StubBackend::new(vec![]);
        let live = item(stub.id(), "Kids (Live)", "live-file");
        stub.script_polls(vec![Ok(search_result(
            "search",
            SearchState::Completed,
            vec![group(stub.id(), vec![live], 0.9)],
        ))]);
        let result = search_candidate(
            &db,
            &searched(&stub),
            SEEDED_ADMIN_ID,
            "MGMT",
            "Kids",
            None,
            true,
        )
        .await
        .unwrap();
        assert!(matches!(result, CandidateSearch::Missed(_)));
        assert!(kept_out(&db).await.is_empty());
    }

    #[tokio::test]
    async fn a_search_that_finds_the_track_answers_its_items_and_starts_its_count_again() {
        let db = crate::db::test_db::migrated().await;
        for _ in 1..SEARCH_MISSES_KEPT_OUT {
            record_in(&db, SEEDED_ADMIN_ID, "MGMT", "Kids")
                .await
                .unwrap();
        }
        let stub = StubBackend::new(vec![]);
        let kids = item(stub.id(), "Kids", "kids-1");
        stub.script_polls(vec![Ok(search_result(
            "search",
            SearchState::Completed,
            vec![group(stub.id(), vec![kids.clone()], 0.9)],
        ))]);
        let found = search_candidate(
            &db,
            &searched(&stub),
            SEEDED_ADMIN_ID,
            "MGMT",
            "Kids",
            Some("Oracular Spectacular"),
            false,
        )
        .await
        .unwrap();
        assert!(
            matches!(&found, CandidateSearch::Found(items) if *items == [kids.clone()]),
            "{found:?}"
        );
        let specs = stub.specs();
        let wanted = &specs[0].tracks[0];
        assert_eq!(
            (
                wanted.artist.as_str(),
                wanted.title.as_str(),
                wanted.album_title.as_deref()
            ),
            ("MGMT", "Kids", Some("Oracular Spectacular"))
        );
        record_in(&db, SEEDED_ADMIN_ID, "MGMT", "Kids")
            .await
            .unwrap();
        assert!(
            kept_out(&db).await.is_empty(),
            "the misses before the find still count"
        );
    }

    #[test]
    fn discovery_refusals_keep_their_text() {
        use FailureCode::*;
        use RetryAdvice::*;
        for (f, code, retry, message) in [
            (
                generation_running(),
                AlreadyRunning,
                NotRetryable,
                "Discovery generation already in progress",
            ),
            (
                discovery_disabled(),
                InvalidInput,
                NotRetryable,
                "Discovery is not enabled",
            ),
            (
                discovery_folder_required(),
                FolderRequired,
                NeedsUser,
                "No download folder configured for discovery",
            ),
        ] {
            assert_eq!(
                (f.code, f.stage, f.retry, f.message.as_str()),
                (code, Stage::Input, retry, message)
            );
        }
        let action = discovery_folder_required().user_action.unwrap();
        assert_eq!(
            (action.code, action.what.as_str(), action.where_.as_str()),
            (
                UserActionCode::AddFolder,
                "Set your library folder",
                "Settings > My Library"
            )
        );
    }

    #[test]
    fn an_engine_failure_fails_the_run_only_when_nothing_was_imported() {
        use crate::core::recommend::no_listening_data;
        use shared::navidrome::{GenerationResult, ProfileGenerationStats};

        let imported = GenerationResult {
            total_imported: 10,
            profiles: vec![ProfileGenerationStats {
                profile: "Conservative".into(),
                imports_succeeded: 10,
                ..Default::default()
            }],
        };
        let importer = Failure::new(
            FailureCode::ImporterBroken,
            Stage::Import,
            RetryAdvice::NeedsUser,
            "beets cannot start",
        );
        assert_eq!(
            run_outcome(imported.clone(), None, Some(no_listening_data())),
            Ok(imported.clone())
        );
        assert_eq!(
            run_outcome(GenerationResult::default(), None, Some(no_listening_data())),
            Err(no_listening_data())
        );
        assert_eq!(
            run_outcome(
                imported.clone(),
                Some(importer.clone()),
                Some(no_listening_data())
            ),
            Err(importer)
        );
        assert_eq!(run_outcome(imported.clone(), None, None), Ok(imported));
    }

    #[test]
    fn a_run_database_failure_keeps_the_database_text_at_its_stage() {
        use shared::failure::{Cause, Service};
        let raw = "error returned from database: (code: 5) database is locked";
        let f = run_database_failure(Stage::SourceSearch, raw.to_string());
        assert_eq!(
            (f.code, f.stage, f.retry, f.message.as_str()),
            (
                FailureCode::SettingsUnreadable,
                Stage::SourceSearch,
                RetryAdvice::SameSourceLater,
                raw
            )
        );
        assert_eq!(f.cause, Some(Cause::new(Service::Database, None, raw)));
    }

    #[test]
    fn classify_discovery_keeps_config_failures_out_of_history() {
        use super::{classify_discovery, DiscoveryImport};
        use soulbeet::{ImportOutcome, SkipReason, TimeoutKind};
        use std::time::Duration;

        let cases = [
            (
                ImportOutcome::Imported {
                    untagged: false,
                    warnings: vec![],
                    items: vec![],
                    failure: None,
                },
                DiscoveryImport::Imported,
            ),
            (
                ImportOutcome::Skipped(SkipReason::NoMatch { candidates: None }),
                DiscoveryImport::Permanent,
            ),
            (
                ImportOutcome::Skipped(SkipReason::AlreadyInLibrary { existing: vec![] }),
                DiscoveryImport::Permanent,
            ),
            (
                ImportOutcome::Skipped(SkipReason::NothingToImport),
                DiscoveryImport::Failed,
            ),
            (
                ImportOutcome::LookupFailed {
                    source: "MusicBrainz".into(),
                    message: "timed out".into(),
                },
                DiscoveryImport::Failed,
            ),
            (
                ImportOutcome::Failed {
                    kind: soulbeet::FailKind::Beets,
                    message: "beets exited with code 1".into(),
                },
                DiscoveryImport::Failed,
            ),
            (
                ImportOutcome::TimedOut {
                    limit: TimeoutKind::Idle(Duration::from_secs(180)),
                    last_line: None,
                },
                DiscoveryImport::Failed,
            ),
            (
                ImportOutcome::Refused {
                    issue: "No metadata source plugin loaded".into(),
                },
                DiscoveryImport::Failed,
            ),
        ];
        for (outcome, expected) in cases {
            assert_eq!(classify_discovery(&outcome), expected, "{outcome:?}");
        }
    }

    /// A track waiting on `items[0]`, with the rest as its alternates. Its
    /// transfer id is the one `StubBackend` would hand out, `t-<file>`.
    fn queued_track(
        items: Vec<DownloadableItem>,
        backend: &Arc<dyn DownloadBackend>,
    ) -> QueuedTrack {
        let batch = batch("Kowloon - Wake Up");
        let key = transfer_key(backend.id(), &items[0].source, &items[0].id);
        TransferRegistry::global().claim(std::slice::from_ref(&key), &batch);
        QueuedTrack {
            artist: "Kowloon".to_string(),
            track: "Wake Up".to_string(),
            album: Some("Come Over".to_string()),
            transfer_id: format!("t-{}", items[0].id),
            key,
            batch,
            failing_since: None,
            retry_pending_since: None,
            pool: SourcePool::single(items),
            abandoned: Vec::new(),
            reason_json: None,
            culture_bucket: None,
            expected_duration_s: None,
            released: false,
        }
    }

    /// Backdate a track's failure so it has already outlived the confirmation
    /// window, letting a single poll act on it without sleeping through it.
    fn already_confirmed_failing(qt: &mut QueuedTrack) {
        qt.failing_since = Some(tokio::time::Instant::from_std(
            std::time::Instant::now()
                .checked_sub(FAILED_STATE_CONFIRM + std::time::Duration::from_secs(1))
                .expect("monotonic clock younger than the confirmation window"),
        ));
    }

    fn failed(source: &str, path: &str) -> DownloadProgress {
        transfer(
            source,
            path,
            &format!("t-{path}"),
            DownloadState::Failed("Transfer rejected".to_string()),
        )
    }

    fn live(source: &str, path: &str) -> DownloadProgress {
        transfer(source, path, &format!("t-{path}"), DownloadState::Queued)
    }

    fn completed(source: &str, path: &str) -> DownloadProgress {
        transfer(source, path, &format!("t-{path}"), DownloadState::Completed)
    }

    fn pending_of(queued: &[QueuedTrack]) -> HashSet<String> {
        queued.iter().map(|q| q.transfer_id.clone()).collect()
    }

    fn stub() -> Arc<dyn DownloadBackend> {
        StubBackend::new(vec![ScriptedOutcome::Enqueued])
    }

    #[tokio::test]
    async fn a_retry_moves_the_whole_identity_to_the_new_peer() {
        let backend = stub();
        let mut queued = vec![queued_track(
            vec![
                item("peer_a", "Wake Up", "a/07 - Wake Up.flac"),
                item("peer_b", "Wake Up", "b/07 - Wake Up.flac"),
            ],
            &backend,
        )];
        let dead = queued[0].key.clone();
        let mut pending = pending_of(&queued);
        let mut failed_ids = HashSet::new();
        already_confirmed_failing(&mut queued[0]);

        settle_poll(
            &mut queued,
            &[failed("peer_a", "a/07 - Wake Up.flac")],
            &mut pending,
            &mut failed_ids,
            &backend,
        )
        .await;

        // Peer, path and transfer id identify the transfer together: leaving
        // any of them on the dead peer would lose sight of the retry.
        assert_eq!(
            queued[0].key,
            transfer_key(backend.id(), "peer_b", "b/07 - Wake Up.flac")
        );
        assert_eq!(queued[0].transfer_id, "t-b/07 - Wake Up.flac");
        assert_eq!(pending, pending_of(&queued));
        assert!(failed_ids.is_empty());
        let other = batch("Y");
        assert!(
            TransferRegistry::global().may_adopt(&dead, &other.owner),
            "the dead peer's key is free again"
        );
        assert!(
            !TransferRegistry::global().may_adopt(&queued[0].key, &other.owner),
            "the retry's key is the track's"
        );
    }

    #[tokio::test]
    async fn a_dead_transfer_listed_first_does_not_shadow_the_live_one() {
        // One peer holding the track in two directories is two ranked items,
        // so an alternate can be the peer that just failed, and both its
        // transfers are listed for that peer.
        let backend = stub();
        let mut queued = vec![queued_track(
            vec![
                item("peer_a", "Wake Up", "b/07 - Wake Up.flac"),
                item("peer_a", "Wake Up", "c/07 - Wake Up.flac"),
            ],
            &backend,
        )];
        let mut pending = pending_of(&queued);
        let mut failed_ids = HashSet::new();
        already_confirmed_failing(&mut queued[0]);
        let downloads = vec![
            failed("peer_a", "a/07 - Wake Up.flac"),
            live("peer_a", "b/07 - Wake Up.flac"),
        ];

        settle_poll(
            &mut queued,
            &downloads,
            &mut pending,
            &mut failed_ids,
            &backend,
        )
        .await;

        assert_eq!(queued[0].transfer_id, "t-b/07 - Wake Up.flac");
        assert_eq!(pending, pending_of(&queued));
        assert!(failed_ids.is_empty());
        assert_eq!(
            queued[0].pool.attempts_used(0),
            1,
            "the live transfer must not cost the track a source"
        );
    }

    #[tokio::test]
    async fn a_completed_retry_is_read_past_the_dead_transfer_it_replaced() {
        let backend = stub();
        let mut queued = vec![queued_track(
            vec![
                item("peer_a", "Wake Up", "b/07 - Wake Up.flac"),
                item("peer_a", "Wake Up", "c/07 - Wake Up.flac"),
            ],
            &backend,
        )];
        let mut pending = pending_of(&queued);
        let mut failed_ids = HashSet::new();
        already_confirmed_failing(&mut queued[0]);
        let downloads = vec![
            failed("peer_a", "a/07 - Wake Up.flac"),
            completed("peer_a", "b/07 - Wake Up.flac"),
        ];

        settle_poll(
            &mut queued,
            &downloads,
            &mut pending,
            &mut failed_ids,
            &backend,
        )
        .await;

        assert!(pending.is_empty(), "the track settled as done");
        assert!(failed_ids.is_empty());
        assert_eq!(queued[0].transfer_id, "t-b/07 - Wake Up.flac");
        assert_eq!(queued[0].pool.attempts_used(0), 1);
    }

    #[tokio::test]
    async fn settle_poll_ignores_a_same_name_transfer_with_another_id() {
        // slskd keeps records of earlier downloads of the same file from the
        // same peer, say an earlier discovery run's. Neither settles this
        // track: a finished one would send the import looking for a file this
        // transfer never wrote, and a failed one would cost it a peer.
        let backend = stub();
        let mut queued = vec![queued_track(
            vec![
                item("peer_a", "Wake Up", "a/07 - Wake Up.flac"),
                item("peer_b", "Wake Up", "b/07 - Wake Up.flac"),
            ],
            &backend,
        )];
        let mut pending = pending_of(&queued);
        let mut failed_ids = HashSet::new();
        already_confirmed_failing(&mut queued[0]);
        let downloads = vec![
            transfer(
                "peer_a",
                "a/07 - Wake Up.flac",
                "t-earlier",
                DownloadState::Completed,
            ),
            transfer(
                "peer_a",
                "a/07 - Wake Up.flac",
                "t-older",
                DownloadState::Failed("Transfer rejected".to_string()),
            ),
        ];

        settle_poll(
            &mut queued,
            &downloads,
            &mut pending,
            &mut failed_ids,
            &backend,
        )
        .await;

        assert_eq!(pending, pending_of(&queued), "still waiting on its own id");
        assert!(failed_ids.is_empty());
        assert_eq!(queued[0].transfer_id, "t-a/07 - Wake Up.flac");
        assert_eq!(queued[0].pool.attempts_used(0), 1);
    }

    #[tokio::test]
    async fn a_track_that_runs_out_of_peers_is_failed_exactly_once() {
        let backend = stub();
        let mut queued = vec![queued_track(
            vec![
                item("peer_a", "Wake Up", "a/07 - Wake Up.flac"),
                item("peer_b", "Wake Up", "b/07 - Wake Up.flac"),
            ],
            &backend,
        )];
        let mut pending = pending_of(&queued);
        let mut failed_ids = HashSet::new();
        already_confirmed_failing(&mut queued[0]);

        // The first peer dies and the track moves to its only alternate.
        settle_poll(
            &mut queued,
            &[failed("peer_a", "a/07 - Wake Up.flac")],
            &mut pending,
            &mut failed_ids,
            &backend,
        )
        .await;
        assert!(failed_ids.is_empty());

        // The alternate dies too, and there is nothing left to try. The dead
        // first peer is still in slskd's list and must not be counted as a
        // second loss: stats.downloads_failed adds the failed set's size.
        already_confirmed_failing(&mut queued[0]);
        let downloads = vec![
            failed("peer_a", "a/07 - Wake Up.flac"),
            failed("peer_b", "b/07 - Wake Up.flac"),
        ];
        settle_poll(
            &mut queued,
            &downloads,
            &mut pending,
            &mut failed_ids,
            &backend,
        )
        .await;

        assert!(pending.is_empty());
        assert_eq!(failed_ids.len(), 1);
        assert!(failed_ids.contains("t-b/07 - Wake Up.flac"));
    }

    #[tokio::test]
    async fn a_failure_that_clears_on_the_next_poll_never_reaches_another_peer() {
        // slskd 0.26 retries a failed transfer itself, reporting the failure
        // only between its own attempts. Enqueueing a second peer on that
        // sighting would leave two transfers running, and whichever landed
        // second would decide which file the track ends up pointing at.
        let backend = stub();
        let mut queued = vec![queued_track(
            vec![
                item("peer_a", "Wake Up", "a/07 - Wake Up.flac"),
                item("peer_b", "Wake Up", "b/07 - Wake Up.flac"),
            ],
            &backend,
        )];
        let mut pending = pending_of(&queued);
        let mut failed_ids = HashSet::new();

        settle_poll(
            &mut queued,
            &[failed("peer_a", "a/07 - Wake Up.flac")],
            &mut pending,
            &mut failed_ids,
            &backend,
        )
        .await;

        assert_eq!(queued[0].key.peer, "peer_a", "the first sighting waits");
        assert_eq!(queued[0].pool.attempts_used(0), 1);
        assert!(queued[0].failing_since.is_some());
        assert_eq!(pending, pending_of(&queued));

        // slskd's own retry re-queued the transfer, so the failure is gone and
        // the clock must go with it.
        settle_poll(
            &mut queued,
            &[live("peer_a", "a/07 - Wake Up.flac")],
            &mut pending,
            &mut failed_ids,
            &backend,
        )
        .await;

        assert_eq!(queued[0].key.peer, "peer_a");
        assert_eq!(queued[0].pool.attempts_used(0), 1);
        assert!(queued[0].failing_since.is_none());
        assert_eq!(pending, pending_of(&queued));
        assert!(failed_ids.is_empty());
    }

    #[tokio::test]
    async fn a_pending_retry_held_past_its_bound_moves_to_the_next_peer() {
        let backend = stub();
        let mut queued = vec![queued_track(
            vec![
                item("peer_a", "Wake Up", "a/07 - Wake Up.flac"),
                item("peer_b", "Wake Up", "b/07 - Wake Up.flac"),
            ],
            &backend,
        )];
        let mut pending = pending_of(&queued);
        let mut failed_ids = HashSet::new();
        already_confirmed_failing(&mut queued[0]);
        queued[0].retry_pending_since = Some(tokio::time::Instant::from_std(
            std::time::Instant::now()
                .checked_sub(RETRY_PENDING_FOR)
                .expect("monotonic clock younger than the retry window"),
        ));
        let row = DownloadProgress {
            pending_retry: Some(Failure::new(
                FailureCode::TransferConnectionFailed,
                Stage::Transfer,
                RetryAdvice::OtherSource,
                "Connection reset by peer",
            )),
            ..live("peer_a", "a/07 - Wake Up.flac")
        };

        settle_poll(&mut queued, &[row], &mut pending, &mut failed_ids, &backend).await;

        assert_eq!(queued[0].pool.attempts_used(0), 2);
    }

    #[tokio::test]
    async fn a_track_its_user_cancels_is_cancelled_and_not_retried() {
        let stub = StubBackend::new(vec![ScriptedOutcome::Enqueued]);
        let backend: Arc<dyn DownloadBackend> = stub.clone();
        let mut queued = vec![queued_track(
            vec![
                item("peer_a", "Wake Up", "a/07 - Wake Up.flac"),
                item("peer_b", "Wake Up", "b/07 - Wake Up.flac"),
            ],
            &backend,
        )];
        let registry = TransferRegistry::global();
        let own = queued[0].key.clone();
        assert!(registry.request_cancel(&own, &queued[0].batch.owner.user_id));
        let mut pending = pending_of(&queued);
        let mut failed_ids = HashSet::new();

        settle_poll(
            &mut queued,
            &[live("peer_a", "a/07 - Wake Up.flac")],
            &mut pending,
            &mut failed_ids,
            &backend,
        )
        .await;

        assert_eq!(
            stub.cancelled(),
            vec![Cancel::only("peer_a", "t-a/07 - Wake Up.flac")]
        );
        assert!(pending.is_empty());
        assert!(failed_ids.contains("t-a/07 - Wake Up.flac"));
        assert_eq!(queued[0].pool.attempts_used(0), 1, "no other peer");
        assert!(registry.may_adopt(&own, &batch("Y").owner));
    }

    #[tokio::test]
    async fn a_track_cancelled_after_its_transfer_finished_is_still_imported() {
        let stub = StubBackend::new(vec![]);
        let backend: Arc<dyn DownloadBackend> = stub.clone();
        let mut queued = vec![queued_track(
            vec![item("peer_a", "Wake Up", "a/07 - Wake Up.flac")],
            &backend,
        )];
        assert!(TransferRegistry::global()
            .request_cancel(&queued[0].key, &queued[0].batch.owner.user_id));
        let mut pending = pending_of(&queued);
        let mut failed_ids = HashSet::new();

        settle_poll(
            &mut queued,
            &[completed("peer_a", "a/07 - Wake Up.flac")],
            &mut pending,
            &mut failed_ids,
            &backend,
        )
        .await;

        assert!(pending.is_empty());
        assert!(failed_ids.is_empty(), "it settled as done");
        assert!(stub.cancelled().is_empty());
    }

    #[tokio::test]
    async fn a_cancel_asked_for_during_a_tracks_failover_follows_it() {
        let stub = StubBackend::new(vec![ScriptedOutcome::Enqueued]);
        let backend: Arc<dyn DownloadBackend> = stub.clone();
        let mut queued = vec![queued_track(
            vec![
                item("peer_a", "Wake Up", "a/07 - Wake Up.flac"),
                item("peer_b", "Wake Up", "b/07 - Wake Up.flac"),
            ],
            &backend,
        )];
        let registry = TransferRegistry::global();
        let first = queued[0].key.clone();
        let user = queued[0].batch.owner.user_id.clone();
        let mut pending = pending_of(&queued);
        let mut failed_ids = HashSet::new();
        already_confirmed_failing(&mut queued[0]);
        let (reached, release) = stub.hold_downloads();
        let cancel = async {
            reached.notified().await; // the failover's enqueue is in flight
            assert!(registry.request_cancel(&first, &user));
            release.notify_one();
        };

        let dead = [failed("peer_a", "a/07 - Wake Up.flac")];
        tokio::join!(
            settle_poll(&mut queued, &dead, &mut pending, &mut failed_ids, &backend,),
            cancel
        );
        assert_eq!(queued[0].key.peer, "peer_b");
        settle_poll(
            &mut queued,
            &[live("peer_b", "b/07 - Wake Up.flac")],
            &mut pending,
            &mut failed_ids,
            &backend,
        )
        .await;

        assert!(stub
            .cancelled()
            .contains(&Cancel::only("peer_b", "t-b/07 - Wake Up.flac")));
        assert!(pending.is_empty());
        assert!(failed_ids.contains("t-b/07 - Wake Up.flac"));
    }

    // Paused: stop_waiting polls slskd with tokio::time::sleep until the
    // cancel has ended the transfer.
    #[tokio::test(start_paused = true)]
    async fn a_transfer_still_pending_at_the_deadline_is_cancelled_and_its_record_removed() {
        let stub = StubBackend::new(vec![]);
        let backend: Arc<dyn DownloadBackend> = stub.clone();
        let queued = vec![queued_track(
            vec![item("peer_a", "Wake Up", "a/07 - Wake Up.flac")],
            &backend,
        )];
        let mut pending = pending_of(&queued);
        stub.set_listing(vec![transfer(
            "peer_a",
            "a/07 - Wake Up.flac",
            "t-a/07 - Wake Up.flac",
            DownloadState::InProgress,
        )]);
        // slskd lists the transfer Cancelled only once its download task
        // has caught the cancel.
        let slskd = stub.clone();
        tokio::spawn(async move {
            tokio::time::sleep(std::time::Duration::from_secs(3)).await;
            slskd.set_listing(vec![transfer(
                "peer_a",
                "a/07 - Wake Up.flac",
                "t-a/07 - Wake Up.flac",
                DownloadState::Cancelled,
            )]);
        });

        stop_waiting(&queued, &mut pending, &backend).await;

        assert_eq!(
            stub.cancelled(),
            vec![
                Cancel::only("peer_a", "t-a/07 - Wake Up.flac"),
                Cancel::removing("peer_a", "t-a/07 - Wake Up.flac"),
            ]
        );
        assert_eq!(pending, pending_of(&queued), "it is not imported");
    }

    #[tokio::test(start_paused = true)]
    async fn a_cancel_slskd_never_ends_stops_the_wait_after_its_bound() {
        let stub = StubBackend::new(vec![]);
        let backend: Arc<dyn DownloadBackend> = stub.clone();
        let queued = vec![queued_track(
            vec![item("peer_a", "Wake Up", "a/07 - Wake Up.flac")],
            &backend,
        )];
        let mut pending = pending_of(&queued);
        stub.set_listing(vec![transfer(
            "peer_a",
            "a/07 - Wake Up.flac",
            "t-a/07 - Wake Up.flac",
            DownloadState::InProgress,
        )]);
        let start = tokio::time::Instant::now();

        stop_waiting(&queued, &mut pending, &backend).await;

        assert!(start.elapsed() >= CANCEL_SETTLE);
        assert!(start.elapsed() < CANCEL_SETTLE + std::time::Duration::from_secs(2));
        assert_eq!(
            stub.cancelled(),
            vec![Cancel::only("peer_a", "t-a/07 - Wake Up.flac")],
            "slskd removes only a record that ended"
        );
        assert_eq!(pending, pending_of(&queued), "it is not imported");
    }

    #[tokio::test]
    async fn a_transfer_failed_over_from_is_cancelled_then_and_its_record_removed_at_the_end() {
        let stub = StubBackend::new(vec![ScriptedOutcome::Enqueued]);
        let backend: Arc<dyn DownloadBackend> = stub.clone();
        let mut queued = vec![queued_track(
            vec![
                item("peer_a", "Wake Up", "a/07 - Wake Up.flac"),
                item("peer_b", "Wake Up", "b/07 - Wake Up.flac"),
            ],
            &backend,
        )];
        let mut pending = pending_of(&queued);
        let mut failed_ids = HashSet::new();
        already_confirmed_failing(&mut queued[0]);

        settle_poll(
            &mut queued,
            &[failed("peer_a", "a/07 - Wake Up.flac")],
            &mut pending,
            &mut failed_ids,
            &backend,
        )
        .await;

        // slskd may still be retrying it, into this track's folder.
        assert_eq!(
            stub.cancelled(),
            vec![Cancel::only("peer_a", "t-a/07 - Wake Up.flac")]
        );

        stub.set_listing(vec![
            failed("peer_a", "a/07 - Wake Up.flac"),
            completed("peer_b", "b/07 - Wake Up.flac"),
        ]);
        stop_waiting(&queued, &mut pending, &backend).await;

        assert_eq!(
            stub.cancelled(),
            vec![
                Cancel::only("peer_a", "t-a/07 - Wake Up.flac"),
                Cancel::only("peer_b", "t-b/07 - Wake Up.flac"),
                Cancel::removing("peer_a", "t-a/07 - Wake Up.flac"),
            ]
        );
        assert!(pending.is_empty(), "the retry's file is imported");
    }

    #[tokio::test]
    async fn a_transfer_that_finished_before_its_cancel_is_imported_and_keeps_its_record() {
        let stub = StubBackend::new(vec![]);
        let backend: Arc<dyn DownloadBackend> = stub.clone();
        let queued = vec![queued_track(
            vec![item("peer_a", "Wake Up", "a/07 - Wake Up.flac")],
            &backend,
        )];
        let mut pending = pending_of(&queued);
        stub.set_listing(vec![completed("peer_a", "a/07 - Wake Up.flac")]);

        stop_waiting(&queued, &mut pending, &backend).await;

        assert_eq!(
            stub.cancelled(),
            vec![Cancel::only("peer_a", "t-a/07 - Wake Up.flac")],
            "its file may still be on its way out of the incomplete folder"
        );
        assert!(pending.is_empty(), "phase 3 imports it");
    }

    #[tokio::test]
    async fn the_end_of_the_wait_removes_only_this_runs_records_that_ended_without_a_file() {
        let stub = StubBackend::new(vec![]);
        let backend: Arc<dyn DownloadBackend> = stub.clone();
        let queued = vec![
            queued_track(
                vec![item("peer_a", "Wake Up", "a/07 - Wake Up.flac")],
                &backend,
            ),
            queued_track(
                vec![item("peer_b", "Wake Up", "b/07 - Wake Up.flac")],
                &backend,
            ),
        ];
        // The first failed out of peers, the second finished in time.
        let mut pending = HashSet::new();
        stub.set_listing(vec![
            failed("peer_a", "a/07 - Wake Up.flac"),
            completed("peer_b", "b/07 - Wake Up.flac"),
            // An earlier run's record of the same file.
            transfer(
                "peer_a",
                "a/07 - Wake Up.flac",
                "t-earlier",
                DownloadState::Cancelled,
            ),
        ]);

        stop_waiting(&queued, &mut pending, &backend).await;

        assert_eq!(
            stub.cancelled(),
            vec![Cancel::removing("peer_a", "t-a/07 - Wake Up.flac")]
        );
        assert!(pending.is_empty());
    }

    #[tokio::test]
    async fn a_scan_status_that_cannot_be_read_still_starts_the_scan_and_returns_false_on_poll_error()
    {
        use crate::test_navidrome::{user_body, NavidromeFor, NavidromeStub};

        // getLastScanTime's `Internal Error` (server/subsonic/library_scanning.go:16-21):
        // startScan is still invoked, and repeated poll errors return false instead of falsely
        // reporting scan completion.
        let navi = NavidromeStub::start();
        navi.answer(
            "/rest/getScanStatus",
            &[
                r#"{"subsonic-response":{"status":"failed","version":"1.16.1","error":{"code":0,"message":"Internal Error"}}}"#,
                r#"{"subsonic-response":{"status":"failed","version":"1.16.1","error":{"code":0,"message":"Internal Error"}}}"#,
                r#"{"subsonic-response":{"status":"failed","version":"1.16.1","error":{"code":0,"message":"Internal Error"}}}"#,
                r#"{"subsonic-response":{"status":"failed","version":"1.16.1","error":{"code":0,"message":"Internal Error"}}}"#,
            ],
        );
        navi.answer("/rest/getUser", &[&user_body(true)]);
        let db = crate::db::test_db::migrated().await;
        let client = navi.client();
        let navidrome = NavidromeFor(Ok(client.clone()));
        let user = crate::auth::UserId::new(&format!("alice-{}", uuid::Uuid::new_v4()));
        assert!(
            !scan_imports_with_poll(
                &db,
                &navidrome,
                &user,
                &client,
                3,
                tokio::time::Duration::from_millis(1),
                4,
            )
            .await
        );
        assert_eq!(
            navi.asked(),
            vec![
                "/rest/getScanStatus",
                "/rest/getUser",
                "/rest/startScan",
                "/rest/getScanStatus",
                "/rest/getScanStatus",
                "/rest/getScanStatus",
            ]
        );
    }

    #[test]
    fn scan_completed_after_trigger_checks_scanning_triggered_at_and_baseline() {
        use soulbeet::navidrome::models::ScanStatus;

        let parse = |s: &str| chrono::DateTime::parse_from_rfc3339(s).unwrap().with_timezone(&chrono::Utc);
        let triggered = parse("2026-12-05T10:00:00.500Z");
        let before = Some(parse("2026-12-05T09:55:00Z"));

        let status = |scanning: bool, ts: &str| ScanStatus {
            scanning,
            count: 100,
            last_scan: parse(ts),
            error: String::new(),
            elapsed_time: 0,
        };

        // Still scanning -> false even with newer timestamp.
        assert!(!scan_completed_after_trigger(
            &status(true, "2026-12-05T10:00:05Z"),
            before,
            triggered
        ));
        // Unchanged baseline -> false.
        assert!(!scan_completed_after_trigger(
            &status(false, "2026-12-05T09:55:00Z"),
            before,
            triggered
        ));
        // Strictly newer than Navidrome baseline even if Navidrome's clock lags Soulbeet -> true.
        assert!(scan_completed_after_trigger(
            &status(false, "2026-12-05T09:59:59Z"),
            before,
            triggered
        ));
        // Equal to baseline (e.g. Navidrome clock ahead of Soulbeet) -> false.
        assert!(!scan_completed_after_trigger(
            &status(false, "2026-12-05T10:00:10Z"),
            Some(parse("2026-12-05T10:00:10Z")),
            triggered
        ));
        // No baseline available: requires >= triggered_at (floored) and !scanning.
        assert!(!scan_completed_after_trigger(
            &status(false, "2026-12-05T09:59:59Z"),
            None,
            triggered
        ));
        assert!(scan_completed_after_trigger(
            &status(false, "2026-12-05T10:00:00Z"),
            None,
            triggered
        ));
    }

    #[tokio::test]
    async fn scan_imports_returns_false_on_timeout_and_true_when_scan_completes() {
        use crate::test_navidrome::{subsonic_ok, user_body, NavidromeFor, NavidromeStub};

        let stale_ts = (chrono::Utc::now() - chrono::Duration::seconds(60)).to_rfc3339();
        let fresh_ts = (chrono::Utc::now() + chrono::Duration::seconds(5)).to_rfc3339();
        let status_body = |scanning: bool, ts: &str| {
            subsonic_ok(&format!(
                r#""scanStatus":{{"scanning":{scanning},"count":10,"lastScan":"{ts}"}}"#
            ))
        };

        // Timeout case: stays scanning through max_polls -> returns false.
        let navi_timeout = NavidromeStub::start();
        let b0 = status_body(false, &stale_ts);
        let b_scanning = status_body(true, &stale_ts);
        navi_timeout.answer("/rest/getScanStatus", &[&b0, &b_scanning, &b_scanning]);
        navi_timeout.answer("/rest/getUser", &[&user_body(true)]);
        let db = crate::db::test_db::migrated().await;
        let client_timeout = navi_timeout.client();
        let navidrome_timeout = NavidromeFor(Ok(client_timeout.clone()));
        let user = crate::auth::UserId::new(&format!("alice-{}", uuid::Uuid::new_v4()));
        assert!(
            !scan_imports_with_poll(
                &db,
                &navidrome_timeout,
                &user,
                &client_timeout,
                2,
                tokio::time::Duration::from_millis(1),
                2,
            )
            .await
        );

        // Success case: finishes with last_scan >= triggered_at and > before -> returns true.
        let navi_ok = NavidromeStub::start();
        let b_done = status_body(false, &fresh_ts);
        navi_ok.answer("/rest/getScanStatus", &[&b0, &b_scanning, &b_done]);
        navi_ok.answer("/rest/getUser", &[&user_body(true)]);
        let client_ok = navi_ok.client();
        let navidrome_ok = NavidromeFor(Ok(client_ok.clone()));
        assert!(
            scan_imports_with_poll(
                &db,
                &navidrome_ok,
                &user,
                &client_ok,
                2,
                tokio::time::Duration::from_millis(1),
                3,
            )
            .await
        );
    }

    #[tokio::test]
    async fn with_no_linked_account_that_may_scan_none_is_asked_for() {
        use crate::test_navidrome::{subsonic_ok, user_body, NavidromeFor, NavidromeStub};

        let navi = NavidromeStub::start();
        navi.answer(
            "/rest/getScanStatus",
            &[&subsonic_ok(
                r#""scanStatus":{"scanning":false,"count":1342,"folderCount":120,"lastScan":"2026-11-15T10:02:00Z","scanType":"quick","elapsedTime":4000000000}"#,
            )],
        );
        navi.answer("/rest/getUser", &[&user_body(false)]);
        let db = crate::db::test_db::migrated().await;
        let client = navi.client();
        let navidrome = NavidromeFor(Ok(client.clone()));
        let user = crate::auth::UserId::new(&format!("alice-{}", uuid::Uuid::new_v4()));
        let logs = crate::test_log::LogCapture::start();
        assert!(!scan_imports(&db, &navidrome, &user, &client, 3).await);
        assert_eq!(navi.asked(), vec!["/rest/getScanStatus", "/rest/getUser"]);
        // A normal state, not a failure: nothing is logged as one.
        let lines = logs.lines();
        assert!(
            lines.contains(&"No Navidrome account linked to Soulbeet may start a scan: 3 discovery imports appear at Navidrome's next own scan".to_string())
                && !lines.iter().any(|line| line.starts_with("Failed")),
            "{lines:?}"
        );
    }

    mod reconcile {
        use super::super::reconcile_in;
        use crate::auth::UserId;
        use crate::models::user_settings::{UpdateUserSettings, UserSettings};
        use crate::test_navidrome::{
            native_playlist, NavidromeFor, NavidromeStub, ADVENT, BAD_GATEWAY, DISCOVERY_RULES,
        };
        use serde_json::{json, Value};
        use sqlx::SqlitePool;
        use std::collections::HashMap;
        use std::path::Path;

        /// The rules a discovery playlist had before it was scoped to the user's folder in its
        /// library: the profile's folder anywhere in a song's path.
        const UNSCOPED: &str = r#"{"all":[{"contains":{"filepath":"Discovery/Balanced"}}],"sort":"-dateAdded","order":"desc"}"#;

        /// Where Soulbeet sees the root of Navidrome's default library, the parent of alice's
        /// folder (core::folder_of), so her Balanced songs start with alice/Discovery/Balanced/.
        const MUSIC: &str = "/music";

        /// alice with discovery on for Balanced in her folder, `ids` stored as her playlists.
        async fn discovering(ids: &str) -> SqlitePool {
            let db = crate::db::test_db::migrated().await;
            let folder = crate::core::folder_of(&db, "alice").await;
            sqlx::query(
                "INSERT INTO discovery_tracks (id, title, artist, album, path, folder_id, profile)
                 VALUES ('pending', 'Song', 'Artist', 'Album', '/music/alice/Discovery/Balanced/song.flac', ?, 'Balanced')",
            )
            .bind(folder)
            .execute(&db)
            .await
            .unwrap();
            let update = UpdateUserSettings {
                discovery_enabled: Some(true),
                discovery_profiles: Some("Balanced".into()),
                ..Default::default()
            };
            UserSettings::upsert_in(&db, "alice", update).await.unwrap();
            sqlx::query("UPDATE user_settings SET discovery_navidrome_playlist_id = ?")
                .bind(ids)
                .execute(&db)
                .await
                .unwrap();
            db
        }

        /// reconcile_in for alice, with MUSIC as NAVIDROME_MUSIC_PATH.
        async fn reconcile(db: &SqlitePool, of: &NavidromeFor) -> Result<(), String> {
            reconcile_in(db, of, Some(Path::new(MUSIC)), &UserId::new("alice")).await
        }

        async fn stored_ids(db: &SqlitePool) -> HashMap<String, String> {
            let s = UserSettings::get_in(db, "alice").await.unwrap();
            serde_json::from_str(&s.discovery_navidrome_playlist_id.unwrap()).unwrap()
        }

        fn only_advent() -> HashMap<String, String> {
            HashMap::from([("Balanced".to_string(), ADVENT.to_string())])
        }

        /// The bodies sent to `path`, Null for a read.
        fn sent(navi: &NavidromeStub, path: &str) -> Vec<Value> {
            (navi.posted(path).iter())
                .map(|body| match body.is_empty() {
                    true => Value::Null,
                    false => serde_json::from_str(body).unwrap(),
                })
                .collect()
        }

        #[tokio::test]
        async fn enabled_empty_mixes_make_no_playlists_or_navidrome_requests() {
            let db = crate::db::test_db::migrated().await;
            crate::core::folder_of(&db, "alice").await;
            let navi = NavidromeStub::start();
            let of = NavidromeFor(Ok(navi.client()));
            for _ in 0..2 {
                reconcile(&db, &of).await.unwrap();
            }
            assert!(navi.asked().is_empty());
            let settings = UserSettings::get_in(&db, "alice").await.unwrap();
            assert!(settings.discovery_enabled);
            assert_eq!(settings.discovery_navidrome_playlist_id, None);
            assert_eq!(settings.discovery_last_generated_at, None);
        }

        #[tokio::test]
        async fn a_discovery_playlist_that_matches_is_left_alone() {
            let db = discovering(&format!(r#"{{"Balanced":"{ADVENT}"}}"#)).await;
            let navi = NavidromeStub::start();
            let path = format!("/api/playlist/{ADVENT}");
            let playlist = native_playlist(ADVENT, "Fresh Picks", 2, false, Some(DISCOVERY_RULES));
            navi.answer(&path, &[&playlist]);
            let of = NavidromeFor(Ok(navi.client()));
            reconcile(&db, &of).await.unwrap();
            assert_eq!(navi.asked(), ["/auth/login", path.as_str()]);
            assert_eq!(sent(&navi, &path), [Value::Null]);
            assert_eq!(stored_ids(&db).await, only_advent());
        }

        #[tokio::test]
        async fn reconciliation_refuses_another_listeners_playlist_or_a_static_playlist() {
            let db = discovering(&format!(r#"{{"Balanced":"{ADVENT}"}}"#)).await;
            let navi = NavidromeStub::start();
            let path = format!("/api/playlist/{ADVENT}");
            let mut other: Value = serde_json::from_str(&native_playlist(
                ADVENT, "Other mix", 2, false, Some(DISCOVERY_RULES),
            ))
            .unwrap();
            other["ownerName"] = json!("bob");
            let manual = native_playlist(ADVENT, "My playlist", 2, false, None);
            navi.answer(&path, &[&other.to_string(), &manual]);
            let of = NavidromeFor(Ok(navi.client()));
            for _ in 0..2 {
                let error = reconcile(&db, &of).await.unwrap_err();
                assert!(error.contains("this listener's smart playlist"), "{error}");
            }
            assert_eq!(navi.asked(), ["/auth/login", path.as_str(), path.as_str()]);
            assert_eq!(sent(&navi, &path), [Value::Null, Value::Null]);
            assert_eq!(stored_ids(&db).await, only_advent());
        }

        #[tokio::test]
        async fn old_prefix_and_sort_rules_are_repaired_once_without_replacing_the_playlist() {
            let old = r#"{"all":[{"is":{"library_id":1}},{"startsWith":{"filepath":"alice/Discovery/Balanced/"}}],"sort":"-dateAdded","order":"desc"}"#;
            let db = discovering(&format!(r#"{{"Balanced":"{ADVENT}"}}"#)).await;
            let navi = NavidromeStub::start();
            let path = format!("/api/playlist/{ADVENT}");
            let before = native_playlist(ADVENT, "Fresh Picks", 2, false, Some(old));
            let after = native_playlist(ADVENT, "Fresh Picks", 2, false, Some(DISCOVERY_RULES));
            navi.answer(&path, &[&before, &after, &after]);
            let of = NavidromeFor(Ok(navi.client()));
            reconcile(&db, &of).await.unwrap();
            reconcile(&db, &of).await.unwrap();
            let rules: Value = serde_json::from_str(DISCOVERY_RULES).unwrap();
            assert_eq!(
                sent(&navi, &path),
                [Value::Null, json!({ "rules": rules }), Value::Null]
            );
            assert_eq!(stored_ids(&db).await, only_advent());
        }

        #[tokio::test]
        async fn a_discovery_playlist_with_another_name_or_rule_is_changed_in_place() {
            // The unscoped rule is the one every playlist made before had, so it is brought
            // to the scoped one in place.
            let db = discovering(&format!(r#"{{"Balanced":"{ADVENT}"}}"#)).await;
            let navi = NavidromeStub::start();
            let path = format!("/api/playlist/{ADVENT}");
            let renamed = native_playlist(ADVENT, "My mix", 2, false, Some(DISCOVERY_RULES));
            let moved = native_playlist(ADVENT, "Fresh Picks", 2, false, Some(UNSCOPED));
            // Each read, then its update, which Navidrome answers with the playlist.
            navi.answer(&path, &[&renamed, &renamed, &moved, &moved]);
            let of = NavidromeFor(Ok(navi.client()));
            reconcile(&db, &of).await.unwrap();
            reconcile(&db, &of).await.unwrap();
            let rules: Value = serde_json::from_str(DISCOVERY_RULES).unwrap();
            assert_eq!(
                sent(&navi, &path),
                [
                    Value::Null,
                    json!({ "name": "Fresh Picks" }),
                    Value::Null,
                    json!({ "rules": rules }),
                ]
            );
            assert!(
                !navi.asked().contains(&"/api/playlist".to_string()),
                "no playlist is made"
            );
            assert_eq!(stored_ids(&db).await, only_advent());
        }

        #[tokio::test]
        async fn a_discovery_playlist_navidrome_no_longer_has_is_made_again() {
            let db =
                discovering(r#"{"Adventurous":"2kD8sP4vX7zQ1mN5bT3wYa","Balanced":"gone"}"#).await;
            let navi = NavidromeStub::start();
            // deluan/rest controller.go Get, as get_native_playlist reads it.
            navi.answer_with_status(
                "/api/playlist/gone",
                &[(404, r#"{"error":"playlist(id:gone) not found"}"#)],
            );
            let made = native_playlist(ADVENT, "Fresh Picks", 0, false, Some(DISCOVERY_RULES));
            navi.answer("/api/playlist", &[&made]);
            let of = NavidromeFor(Ok(navi.client()));
            reconcile(&db, &of).await.unwrap();
            assert_eq!(
                navi.asked(),
                ["/auth/login", "/api/playlist/gone", "/api/playlist"]
            );
            let created = sent(&navi, "/api/playlist").remove(0);
            let rules: Value = serde_json::from_str(DISCOVERY_RULES).unwrap();
            assert_eq!(
                (&created["name"], &created["rules"]),
                (&json!("Fresh Picks"), &rules)
            );
            assert_eq!(
                stored_ids(&db).await,
                HashMap::from([
                    (
                        "Adventurous".to_string(),
                        "2kD8sP4vX7zQ1mN5bT3wYa".to_string()
                    ),
                    ("Balanced".to_string(), ADVENT.to_string()),
                ])
            );
        }

        #[tokio::test]
        async fn a_failed_read_or_update_is_an_error_and_makes_no_second_playlist() {
            let db = discovering(&format!(r#"{{"Balanced":"{ADVENT}"}}"#)).await;
            let navi = NavidromeStub::start();
            let path = format!("/api/playlist/{ADVENT}");
            let renamed = native_playlist(ADVENT, "My mix", 2, false, Some(DISCOVERY_RULES));
            navi.answer_with_status(
                &path,
                &[
                    (502, BAD_GATEWAY),
                    (200, renamed.as_str()),
                    (500, r#"{"error":"database is locked"}"#),
                ],
            );
            let of = NavidromeFor(Ok(navi.client()));
            let read = reconcile(&db, &of).await.unwrap_err();
            assert!(
                read.starts_with("Balanced: Get playlist failed: HTTP 502"),
                "{read}"
            );
            let update = reconcile(&db, &of).await.unwrap_err();
            assert!(
                update.starts_with("Balanced: Update smart playlist failed: HTTP 500"),
                "{update}"
            );
            assert!(
                !navi.asked().contains(&"/api/playlist".to_string()),
                "no playlist is made"
            );
            assert_eq!(stored_ids(&db).await, only_advent());
        }

        #[tokio::test]
        async fn a_made_playlist_whose_id_cannot_be_saved_is_deleted_and_reported() {
            let db = discovering("{}").await;
            sqlx::query(
                "CREATE TRIGGER no_ids BEFORE UPDATE OF discovery_navidrome_playlist_id
                 ON user_settings BEGIN SELECT RAISE(ABORT, 'disk full'); END",
            )
            .execute(&db)
            .await
            .unwrap();
            let navi = NavidromeStub::start();
            let made = native_playlist(ADVENT, "Fresh Picks", 0, false, Some(DISCOVERY_RULES));
            navi.answer("/api/playlist", &[&made]);
            let of = NavidromeFor(Ok(navi.client()));
            let err = reconcile(&db, &of).await.unwrap_err();
            assert!(err.contains(&format!("id {ADVENT} not saved")), "{err}");
            assert!(err.contains("playlist deleted"), "{err}");
            let path = format!("/api/playlist/{ADVENT}");
            assert_eq!(
                navi.asked(),
                ["/auth/login", "/api/playlist", path.as_str()]
            );
            assert!(stored_ids(&db).await.is_empty());
        }

        #[tokio::test]
        async fn a_season_with_only_kept_songs_gets_its_playlist() {
            let db = discovering("{}").await;
            let mix = json!({
                "slug": "polka", "kind": "seasonal", "custom_name": "Polka",
                "theme_tags": ["polka"],
            });
            let mix = serde_json::from_value(mix).unwrap();
            let alice = crate::core::test_ctx("alice");
            crate::core::contextual::upsert_mix_definition_in(&db, &alice, mix).await.unwrap();
            let dir = tempfile::tempdir().unwrap();
            let kept = dir.path().join("alice/Act/Tune.flac");
            std::fs::create_dir_all(kept.parent().unwrap()).unwrap();
            std::fs::write(&kept, b"audio").unwrap();
            sqlx::query("UPDATE folders SET path = ?")
                .bind(dir.path().join("alice").to_str().unwrap())
                .execute(&db)
                .await
                .unwrap();
            sqlx::query(
                "UPDATE discovery_tracks SET status = 'Promoted', pack_slug = 'polka',
                 profile = 'Seasonal:polka', promoted_path = ?",
            )
            .bind(kept.to_str().unwrap())
            .execute(&db)
            .await
            .unwrap();
            let navi = NavidromeStub::start();
            navi.answer("/api/playlist", &[&native_playlist("pl", "Polka", 1, false, None)]);
            let of = NavidromeFor(Ok(navi.client()));
            reconcile_in(&db, &of, Some(dir.path()), &UserId::new("alice")).await.unwrap();
            let made = sent(&navi, "/api/playlist");
            assert_eq!(made.len(), 1);
            assert!(made[0].to_string().contains("alice/Act/Tune.flac"), "{}", made[0]);
        }

        #[tokio::test]
        async fn a_reconcile_waits_for_the_one_running_for_the_same_user() {
            use crate::core::playlists::{discovery_key, lock};

            let db = discovering(&format!(r#"{{"Balanced":"{ADVENT}"}}"#)).await;
            let navi = NavidromeStub::start();
            let playlist = native_playlist(ADVENT, "Fresh Picks", 2, false, Some(DISCOVERY_RULES));
            navi.answer(&format!("/api/playlist/{ADVENT}"), &[&playlist]);
            let of = NavidromeFor(Ok(navi.client()));
            let running = lock(&discovery_key("alice")).await;
            let mut second = tokio::spawn(async move { reconcile(&db, &of).await });
            let short = std::time::Duration::from_millis(50);
            assert!(
                tokio::time::timeout(short, &mut second).await.is_err(),
                "the second waits while the first runs"
            );
            assert!(navi.asked().is_empty());
            drop(running);
            second.await.unwrap().unwrap();
            assert_eq!(navi.asked().len(), 2);
        }

        #[tokio::test]
        async fn a_discovery_folder_with_no_known_place_leaves_its_playlists_alone() {
            let db = discovering(&format!(r#"{{"Balanced":"{ADVENT}"}}"#)).await;
            sqlx::query("UPDATE discovery_tracks SET path = '/other/song.flac'")
                .execute(&db)
                .await
                .unwrap();
            let navi = NavidromeStub::start();
            let of = NavidromeFor(Ok(navi.client()));
            // No known root and no pending track inside this folder to learn one from.
            reconcile_in(&db, &of, None, &UserId::new("alice"))
                .await
                .unwrap();
            assert!(navi.asked().is_empty(), "{:?}", navi.asked());
            assert_eq!(stored_ids(&db).await, only_advent());
        }
    }

    #[tokio::test]
    async fn seasonal_progress_registers_readable_labels_and_updates_phases() {
        use super::{register_seasonal_progress_profiles, seasonal_progress_label, upsert_progress};
        use shared::navidrome::{DiscoveryProgress, GenerationStatus, ProfilePhase};

        let def = shared::recommendation::builtin_contextual_mixes()
            .into_iter()
            .find(|d| d.slug == "winter_holiday")
            .unwrap();
        assert_eq!(seasonal_progress_label(&def), "Seasonal: Christmas Mix");

        let user_id = format!("test-seasonal-prog-{}", uuid::Uuid::new_v4());
        {
            let mut map = crate::globals::DISCOVERY_PROGRESS.write().await;
            map.insert(
                user_id.clone(),
                DiscoveryProgress {
                    status: GenerationStatus::Running,
                    ..Default::default()
                },
            );
        }

        register_seasonal_progress_profiles(&user_id, &[(def.clone(), None, 10)]).await;
        upsert_progress(
            &user_id,
            "Seasonal: Christmas Mix",
            ProfilePhase::Downloading,
            4,
            10,
        )
        .await;

        let snapshot = {
            let mut map = crate::globals::DISCOVERY_PROGRESS.write().await;
            map.remove(&user_id).unwrap()
        };
        assert_eq!(snapshot.profiles.len(), 1);
        assert_eq!(snapshot.profiles[0].profile, "Seasonal: Christmas Mix");
        assert_eq!(snapshot.profiles[0].phase, ProfilePhase::Downloading);
        assert_eq!(snapshot.profiles[0].current, 4);
        assert_eq!(snapshot.profiles[0].total, 10);
    }

    #[tokio::test]
    async fn search_candidate_rejects_poor_matches_below_score_floor() {
        use super::DISCOVERY_MIN_MATCH_SCORE;

        let db = crate::db::test_db::migrated().await;
        let stub = StubBackend::new(vec![]);
        let low = item(stub.id(), "Wrong Song", "low-1");
        let low_score = DISCOVERY_MIN_MATCH_SCORE - 0.15;
        stub.script_polls(vec![Ok(search_result(
            "search",
            SearchState::Completed,
            vec![group(stub.id(), vec![low.clone()], low_score)],
        ))]);

        let missed = search_candidate(
            &db,
            &searched(&stub),
            SEEDED_ADMIN_ID,
            "MGMT",
            "Kids",
            None,
            false,
        )
        .await
        .unwrap();
        assert!(
            matches!(&missed, CandidateSearch::Missed(f) if f.code == FailureCode::SearchAllFiltered),
            "{missed:?}"
        );

        // When both a qualifying group and a low-confidence group come back, only the qualifying
        // group is kept so failover never falls back to poor matches.
        let good = item(stub.id(), "Kids", "good-1");
        stub.script_polls(vec![Ok(search_result(
            "search",
            SearchState::Completed,
            vec![
                group(stub.id(), vec![good.clone()], DISCOVERY_MIN_MATCH_SCORE + 0.15),
                group(stub.id(), vec![low.clone()], low_score),
            ],
        ))]);
        let found = search_candidate(
            &db,
            &searched(&stub),
            SEEDED_ADMIN_ID,
            "MGMT",
            "Kids",
            None,
            false,
        )
        .await
        .unwrap();
        assert!(
            matches!(&found, CandidateSearch::Found(items) if *items == [good.clone()]),
            "{found:?}"
        );
    }

    #[tokio::test]
    async fn build_discovery_seen_set_skips_live_library_tracks_and_canonical_rejections() {
        use super::build_discovery_seen_set_in;
        use crate::models::contextual::DiscoveryRejectionRow;
        use crate::services::NavidromeLookupError;
        use crate::test_navidrome::{native_song, NavidromeFor, NavidromeStub, BAD_GATEWAY};

        let db = crate::db::test_db::migrated().await;
        let user_id = SEEDED_ADMIN_ID;

        // 1. Rejection recorded with apostrophes must block cached candidate without punctuation.
        DiscoveryRejectionRow::record_in(
            &db,
            user_id,
            "Guns N' Roses",
            "Sweet Child o' Mine",
            None,
            "removed",
            "Balanced",
        )
        .await
        .unwrap();

        // 2. Legacy search-miss row stored with pre-canonical punctuation & remaster text.
        sqlx::query(
            "INSERT INTO discovery_search_misses (user_id, track_key, misses) VALUES (?, ?, ?)",
        )
        .bind(user_id)
        .bind("pink floyd:time (2011 remaster)")
        .bind(SEARCH_MISSES_KEPT_OUT)
        .execute(&db)
        .await
        .unwrap();

        // 3. Live Navidrome library contains a song acquired after the cached pool was generated.
        let navi = NavidromeStub::start();
        let owned = native_song(
            "owned-1",
            "Daft Punk",
            "Aerodynamic (2011 Remaster)",
            212.0,
            None,
        );
        navi.header("/api/song", "X-Total-Count", "1");
        navi.answer("/api/song", &[&format!("[{owned}]")]);

        let seen = build_discovery_seen_set_in(&db, &NavidromeFor(Ok(navi.client())), user_id)
            .await
            .unwrap();

        assert!(
            seen.contains(&seen_key("Daft Punk", "Aerodynamic")),
            "newly owned live Navidrome track must be skipped from cached pool"
        );
        assert!(
            seen.contains(&seen_key("Guns N Roses", "Sweet Child O Mine")),
            "punctuation/apostrophe rejection must match normalized candidate"
        );
        assert!(
            seen.contains(&seen_key("Pink Floyd", "Time")),
            "legacy search-miss key must canonicalize to match candidate"
        );
        assert!(
            !seen.contains(&seen_key("Daft Punk", "Digital Love")),
            "unowned unrejected candidate must remain eligible"
        );

        // 4. Unconfigured or failing Navidrome degrades gracefully without failing the run.
        let unconfigured = build_discovery_seen_set_in(
            &db,
            &NavidromeFor(Err(|| NavidromeLookupError::NoServer)),
            user_id,
        )
        .await
        .unwrap();
        assert!(unconfigured.contains(&seen_key("Guns N Roses", "Sweet Child O Mine")));
        assert!(!unconfigured.contains(&seen_key("Daft Punk", "Aerodynamic")));

        let broken_navi = NavidromeStub::start();
        broken_navi.answer_with_status("/api/song", &[(502, BAD_GATEWAY)]);
        let degraded =
            build_discovery_seen_set_in(&db, &NavidromeFor(Ok(broken_navi.client())), user_id)
                .await
                .unwrap();
        assert!(degraded.contains(&seen_key("Guns N Roses", "Sweet Child O Mine")));
    }

    #[tokio::test]
    async fn reconcile_cleans_up_disabled_seasonal_playlist_even_when_discovery_is_off() {
        use super::reconcile_in;
        use crate::auth::UserId;
        use crate::core::folder_of;
        use crate::db::test_db;
        use crate::models::user_settings::{UpdateUserSettings, UserSettings};
        use crate::test_navidrome::{NavidromeFor, NavidromeStub};

        let db = test_db::migrated().await;
        folder_of(&db, "alice").await;
        UserSettings::upsert_in(
            &db,
            "alice",
            UpdateUserSettings {
                discovery_enabled: Some(false),
                discovery_seasonal_enabled: Some(false),
                ..Default::default()
            },
        )
        .await
        .unwrap();

        // With no stored seasonal playlist ids, reconcile makes zero Navidrome calls.
        let idle_navi = NavidromeStub::start();
        reconcile_in(
            &db,
            &NavidromeFor(Ok(idle_navi.client())),
            None,
            &UserId::new("alice"),
        )
        .await
        .unwrap();
        assert!(idle_navi.asked().is_empty());

        // With a lingering seasonal playlist id (e.g. from a prior Navidrome outage), reconcile
        // retries deletion even while discovery_enabled is false.
        crate::models::contextual::ContextualMixStateRow::upsert_playlist_id_in(
            &db,
            "alice",
            "winter_holiday",
            Some("sp-retry-1"),
            Some("2027-01-05"),
        )
        .await
        .unwrap();

        let navi = NavidromeStub::start();
        reconcile_in(
            &db,
            &NavidromeFor(Ok(navi.client())),
            None,
            &UserId::new("alice"),
        )
        .await
        .unwrap();
        assert_eq!(navi.asked(), ["/auth/login", "/api/playlist/sp-retry-1"]);
        let state = crate::models::contextual::ContextualMixStateRow::get_in(
            &db,
            "alice",
            "winter_holiday",
        )
        .await
        .unwrap()
        .unwrap();
        assert_eq!(state.navidrome_playlist_id, None);
    }

    #[tokio::test(start_paused = true)]
    async fn seasonal_refill_coalesces_rapid_drops_into_single_run() {
        use super::{
            SeasonalGenerationOutcome, SeasonalRefillScheduler, SEASONAL_DRY_RUN_COOLDOWN,
            SEASONAL_REFILL_DEBOUNCE,
        };
        use std::collections::{HashMap, HashSet};
        use std::sync::{Arc, Mutex};
        use tokio::time::Duration;

        type RecordedCalls = Arc<Mutex<Vec<(String, HashSet<String>)>>>;

        let scheduler = Arc::new(SeasonalRefillScheduler::new(
            SEASONAL_REFILL_DEBOUNCE,
            SEASONAL_DRY_RUN_COOLDOWN,
        ));
        let calls: RecordedCalls = Arc::new(Mutex::new(Vec::new()));
        let done = Arc::new(tokio::sync::Notify::new());

        let make_runner = |calls: RecordedCalls, done: Arc<tokio::sync::Notify>| {
            move |uid: String, slugs: HashSet<String>| {
                let calls = calls.clone();
                let done = done.clone();
                async move {
                    let per_slug_imported: HashMap<String, u32> =
                        slugs.iter().map(|s| (s.clone(), 1)).collect();
                    let total_imported = per_slug_imported.values().sum();
                    calls.lock().unwrap().push((uid, slugs));
                    done.notify_one();
                    Ok(SeasonalGenerationOutcome {
                        total_imported,
                        per_slug_imported,
                    })
                }
            }
        };

        // Empty / whitespace slugs are ignored.
        assert!(!scheduler.schedule_with_runner(
            "alice".into(),
            "".into(),
            make_runner(calls.clone(), done.clone()),
        ));
        assert!(!scheduler.schedule_with_runner(
            "alice".into(),
            "   ".into(),
            make_runner(calls.clone(), done.clone()),
        ));

        // 5 rapid drops spaced 2s apart must coalesce into a single background refill pass.
        for i in 0..5 {
            let slug = if i == 4 {
                "new_years_eve"
            } else {
                "winter_holiday"
            };
            assert!(scheduler.schedule_with_runner(
                "alice".into(),
                slug.into(),
                make_runner(calls.clone(), done.clone()),
            ));
            tokio::time::advance(Duration::from_secs(2)).await;
        }
        tokio::task::yield_now().await;
        assert!(
            calls.lock().unwrap().is_empty(),
            "refill must not fire before the trailing debounce window completes"
        );

        // Advance past the trailing 12s debounce from the 5th drop.
        tokio::time::advance(SEASONAL_REFILL_DEBOUNCE).await;
        done.notified().await;

        let recorded = calls.lock().unwrap().clone();
        assert_eq!(recorded.len(), 1);
        assert_eq!(recorded[0].0, "alice");
        assert_eq!(
            recorded[0].1,
            HashSet::from(["winter_holiday".to_string(), "new_years_eve".to_string()])
        );
    }

    #[tokio::test(start_paused = true)]
    async fn seasonal_refill_mid_flight_drop_sets_dirty_and_runs_followup_pass() {
        use super::{
            SeasonalGenerationOutcome, SeasonalRefillScheduler, SEASONAL_DRY_RUN_COOLDOWN,
            SEASONAL_REFILL_DEBOUNCE,
        };
        use std::collections::{HashMap, HashSet};
        use std::sync::atomic::{AtomicUsize, Ordering};
        use std::sync::{Arc, Mutex};

        let scheduler = Arc::new(SeasonalRefillScheduler::new(
            SEASONAL_REFILL_DEBOUNCE,
            SEASONAL_DRY_RUN_COOLDOWN,
        ));
        let calls: Arc<Mutex<Vec<HashSet<String>>>> = Arc::new(Mutex::new(Vec::new()));
        let started_first = Arc::new(tokio::sync::Notify::new());
        let release_first = Arc::new(tokio::sync::Notify::new());
        let finished_second = Arc::new(tokio::sync::Notify::new());
        let run_count = Arc::new(AtomicUsize::new(0));

        let runner = {
            let calls = calls.clone();
            let started_first = started_first.clone();
            let release_first = release_first.clone();
            let finished_second = finished_second.clone();
            let run_count = run_count.clone();
            move |_uid: String, slugs: HashSet<String>| {
                let calls = calls.clone();
                let started_first = started_first.clone();
                let release_first = release_first.clone();
                let finished_second = finished_second.clone();
                let run_count = run_count.clone();
                async move {
                    let pass = run_count.fetch_add(1, Ordering::SeqCst);
                    calls.lock().unwrap().push(slugs.clone());
                    if pass == 0 {
                        started_first.notify_one();
                        release_first.notified().await;
                    }
                    let per_slug_imported: HashMap<String, u32> =
                        slugs.into_iter().map(|s| (s, 1)).collect();
                    let total_imported = per_slug_imported.values().sum();
                    if pass == 1 {
                        finished_second.notify_one();
                    }
                    Ok(SeasonalGenerationOutcome {
                        total_imported,
                        per_slug_imported,
                    })
                }
            }
        };

        assert!(scheduler.schedule_with_runner("alice".into(), "winter_holiday".into(), runner.clone()));
        tokio::time::advance(SEASONAL_REFILL_DEBOUNCE).await;
        started_first.notified().await;

        // Drop another track while the first refill pass is still in flight.
        assert!(scheduler.schedule_with_runner("alice".into(), "winter_holiday".into(), runner));
        {
            let states = scheduler.states.lock().unwrap();
            let st = states.get("alice").unwrap();
            assert!(st.in_flight);
            assert!(st.dirty);
            assert!(st.pending_slugs.contains("winter_holiday"));
        }

        // Finish pass 1; worker must automatically execute one follow-up pass.
        release_first.notify_one();
        tokio::time::advance(SEASONAL_REFILL_DEBOUNCE).await;
        finished_second.notified().await;

        let recorded = calls.lock().unwrap().clone();
        assert_eq!(recorded.len(), 2);
        assert_eq!(recorded[0], HashSet::from(["winter_holiday".to_string()]));
        assert_eq!(recorded[1], HashSet::from(["winter_holiday".to_string()]));
    }

    #[tokio::test(start_paused = true)]
    async fn seasonal_refill_dry_run_cooldown_blocks_loop_and_resets_on_success() {
        use super::{
            SeasonalGenerationOutcome, SeasonalRefillScheduler, SEASONAL_DRY_RUN_COOLDOWN,
            SEASONAL_REFILL_DEBOUNCE,
        };
        use std::collections::{HashMap, HashSet};
        use std::sync::atomic::{AtomicU32, Ordering};
        use std::sync::{Arc, Mutex};
        use tokio::time::Duration;

        let scheduler = Arc::new(SeasonalRefillScheduler::new(
            SEASONAL_REFILL_DEBOUNCE,
            SEASONAL_DRY_RUN_COOLDOWN,
        ));
        let calls: Arc<Mutex<Vec<HashSet<String>>>> = Arc::new(Mutex::new(Vec::new()));
        let imported_to_return = Arc::new(AtomicU32::new(0));
        let started = Arc::new(tokio::sync::Notify::new());
        let release = Arc::new(tokio::sync::Notify::new());
        let done = Arc::new(tokio::sync::Notify::new());

        let make_runner = |hold: bool| {
            let calls = calls.clone();
            let imported_to_return = imported_to_return.clone();
            let started = started.clone();
            let release = release.clone();
            let done = done.clone();
            move |_uid: String, slugs: HashSet<String>| {
                let calls = calls.clone();
                let imported_to_return = imported_to_return.clone();
                let started = started.clone();
                let release = release.clone();
                let done = done.clone();
                async move {
                    calls.lock().unwrap().push(slugs.clone());
                    if hold {
                        started.notify_one();
                        release.notified().await;
                    }
                    let count = imported_to_return.load(Ordering::SeqCst);
                    let per_slug_imported: HashMap<String, u32> =
                        slugs.into_iter().map(|s| (s, count)).collect();
                    let total_imported = per_slug_imported.values().sum();
                    done.notify_one();
                    Ok(SeasonalGenerationOutcome {
                        total_imported,
                        per_slug_imported,
                    })
                }
            }
        };

        // Pass 1 returns 0 imported (dry run) while a mid-flight drop arrives for the same slug.
        // The worker must enter dry-run cooldown and NOT spin into an immediate retry loop.
        assert!(scheduler.schedule_with_runner(
            "alice".into(),
            "winter_holiday".into(),
            make_runner(true),
        ));
        tokio::time::advance(SEASONAL_REFILL_DEBOUNCE).await;
        started.notified().await;
        assert!(scheduler.schedule_with_runner(
            "alice".into(),
            "winter_holiday".into(),
            make_runner(false),
        ));
        release.notify_one();
        done.notified().await;
        tokio::time::advance(SEASONAL_REFILL_DEBOUNCE * 2).await;
        tokio::task::yield_now().await;
        assert_eq!(calls.lock().unwrap().len(), 1);

        // Subsequent drop within the 10-minute cooldown is suppressed for winter_holiday...
        tokio::time::advance(Duration::from_secs(60)).await;
        assert!(!scheduler.schedule_with_runner(
            "alice".into(),
            "winter_holiday".into(),
            make_runner(false),
        ));

        // ...but an unrelated seasonal pack (new_years_eve) is unaffected by winter_holiday's cooldown.
        imported_to_return.store(1, Ordering::SeqCst);
        assert!(scheduler.schedule_with_runner(
            "alice".into(),
            "new_years_eve".into(),
            make_runner(false),
        ));
        tokio::time::advance(SEASONAL_REFILL_DEBOUNCE).await;
        done.notified().await;
        assert_eq!(calls.lock().unwrap().len(), 2);
        assert_eq!(
            calls.lock().unwrap()[1],
            HashSet::from(["new_years_eve".to_string()])
        );

        // Once the dry-run cooldown elapses, winter_holiday runs again and succeeds (imported = 1),
        // resetting its cooldown so an immediate follow-up drop is NOT suppressed.
        tokio::time::advance(SEASONAL_DRY_RUN_COOLDOWN).await;
        assert!(scheduler.schedule_with_runner(
            "alice".into(),
            "winter_holiday".into(),
            make_runner(false),
        ));
        tokio::time::advance(SEASONAL_REFILL_DEBOUNCE).await;
        done.notified().await;
        assert_eq!(calls.lock().unwrap().len(), 3);

        // Immediate follow-up drop succeeds without waiting for a cooldown.
        assert!(scheduler.schedule_with_runner(
            "alice".into(),
            "winter_holiday".into(),
            make_runner(false),
        ));
        tokio::time::advance(SEASONAL_REFILL_DEBOUNCE).await;
        done.notified().await;
        assert_eq!(calls.lock().unwrap().len(), 4);
    }

    #[tokio::test]
    async fn a_song_kept_from_a_seasonal_mix_needs_no_other_song_until_it_is_gone() {
        let db = crate::db::test_db::migrated().await;
        let folder = crate::core::folder_of(&db, "alice").await;
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("kept.flac");
        std::fs::write(&file, b"audio").unwrap();
        for n in 1..=25 {
            sqlx::query(
                "INSERT INTO discovery_tracks
                 (id, title, artist, album, path, folder_id, profile, status, created_at, pack_slug)
                 VALUES (?1, ?1, ?1, 'Album', '/music/' || ?1, ?2, 'Seasonal:winter_holiday',
                         'Pending', '2026-12-02 12:00:00', 'winter_holiday')",
            )
            .bind(n.to_string())
            .bind(&folder)
            .execute(&db)
            .await
            .unwrap();
        }
        let needed = |now: &'static str| {
            let (db, folder) = (db.clone(), folder.clone());
            async move {
                let only = std::collections::HashSet::from(["winter_holiday".to_string()]);
                let now = now.parse().unwrap();
                let work = super::collect_seasonal_work_for_slugs_in(
                    &db, "alice", &folder, now, Some(&only),
                )
                .await
                .unwrap()
                .1;
                work.first().map_or(0, |(_, _, needed)| *needed)
            }
        };
        let dec = "2026-12-24T12:00:00Z";
        assert_eq!(needed(dec).await, 0);
        sqlx::query("UPDATE discovery_tracks SET status = 'Promoted', promoted_path = ? WHERE id = '7'")
            .bind(file.to_str().unwrap())
            .execute(&db)
            .await
            .unwrap();
        assert_eq!(needed(dec).await, 0, "the kept song is still in the mix");
        // Next year it leaves room for a new song.
        assert_eq!(needed("2027-12-10T12:00:00Z").await, 1);
        std::fs::remove_file(&file).unwrap();
        assert_eq!(needed(dec).await, 1, "deleted from the library");
    }

    #[tokio::test]
    async fn seasonal_work_filters_by_slugs_and_detects_partial_fill() {
        use super::{
            collect_seasonal_work_for_slugs_in, should_schedule_seasonal_refill_on_refresh_in,
        };
        use crate::core::folder_of;
        use crate::db::test_db;
        use crate::models::user_settings::{UpdateUserSettings, UserSettings};
        use shared::recommendation::{
            CalendarWindow, ContextualMixKind, ContextualMixSummary, UpsertContextualMixRequest,
        };
        use std::collections::HashSet;

        let db = test_db::migrated().await;
        let folder_id = folder_of(&db, "alice").await;
        UserSettings::upsert_in(
            &db,
            "alice",
            UpdateUserSettings {
                discovery_enabled: Some(true),
                discovery_seasonal_enabled: Some(true),
                ..Default::default()
            },
        )
        .await
        .unwrap();

        // Add a second custom seasonal mix active on Dec 15 alongside winter_holiday.
        let alice_ctx = crate::core::test_ctx("alice");
        crate::core::contextual::upsert_mix_definition_in(
            &db,
            &alice_ctx,
            UpsertContextualMixRequest {
                slug: "december_jazz".into(),
                kind: ContextualMixKind::Seasonal,
                custom_name: Some("December Jazz".into()),
                custom_description: None,
                global: false,
                enabled: Some(true),
                theme_tags: vec!["jazz".into()],
                international_queries: vec!["Winter Jazz".into()],
                calendar_window: Some(CalendarWindow::new(12, 1, 12, 31, 5)),
                hour_window: None,
                days_of_week: vec![],
                weather_conditions: vec![],
                always_surfaced: false,
                countries: vec![],
                owned_ratio: 0.0,
                default_local_ratio: None,
                exclude_from_core_taste: true,
                offline_priority: false,
                target_tracks: 5,
                sync_to_navidrome: true,
                selection_rules: None,
            },
        )
        .await
        .unwrap();

        let dec_15 = "2026-12-15T12:00:00Z"
            .parse::<chrono::DateTime<chrono::Utc>>()
            .unwrap();

        // Partially fill december_jazz with 2 of 5 tracks.
        for idx in 0..2 {
            sqlx::query(
                "INSERT INTO discovery_tracks \
                    (id, title, artist, album, path, folder_id, profile, status, pack_slug) \
                 VALUES (?, ?, 'Miles', 'Winter', ?, ?, 'Seasonal:december_jazz', 'Pending', 'december_jazz')",
            )
            .bind(format!("dj-{idx}"))
            .bind(format!("Track {idx}"))
            .bind(format!("/music/alice/Discovery/Seasonal/december_jazz/{idx}.flac"))
            .bind(&folder_id)
            .execute(&db)
            .await
            .unwrap();
        }

        // Unfiltered work sees both winter_holiday (needed 25) and december_jazz (partial fill: needed 3).
        let (_, all_work) =
            collect_seasonal_work_for_slugs_in(&db, "alice", &folder_id, dec_15, None)
                .await
                .unwrap();
        let all_needed: std::collections::HashMap<String, usize> = all_work
            .iter()
            .map(|(def, _, needed)| (def.slug.clone(), *needed))
            .collect();
        assert_eq!(all_needed.get("winter_holiday"), Some(&25));
        assert_eq!(all_needed.get("december_jazz"), Some(&3));

        // Scoped slug filter only collects december_jazz, ignoring winter_holiday and inactive halloween.
        let scoped = HashSet::from(["december_jazz".to_string(), "halloween".to_string()]);
        let (_, filtered_work) =
            collect_seasonal_work_for_slugs_in(&db, "alice", &folder_id, dec_15, Some(&scoped))
                .await
                .unwrap();
        assert_eq!(filtered_work.len(), 1);
        assert_eq!(filtered_work[0].0.slug, "december_jazz");
        assert_eq!(filtered_work[0].2, 3);

        // Refresh hook returns true for partially filled active seasonal mix...
        let make_summary = |slug: &str, kind: ContextualMixKind, target_tracks: u32| {
            ContextualMixSummary {
                slug: slug.into(),
                kind,
                i18n_key: format!("mix.seasonal.{slug}"),
                custom_name: None,
                custom_description: None,
                built_in: false,
                country_code: None,
                local_pct: None,
                owned_pct: 0,
                offline_priority: false,
                exclude_from_core_taste: true,
                steering: None,
                active_from: None,
                active_until: None,
                expires_at: None,
                navidrome_playlist_id: None,
                weather_badge: None,
                track_count: 2,
                target_tracks,
                valid_until_unix_ms: None,
                preparation_state: None,
                preparation_phase: None,
                preparation_current: None,
                preparation_total: None,
                taste_island: None,
            }
        };
        assert!(
            should_schedule_seasonal_refill_on_refresh_in(
                &db,
                "alice",
                &make_summary("december_jazz", ContextualMixKind::Seasonal, 5),
                dec_15,
            )
            .await
        );
        // ...false for inactive seasonal mix...
        assert!(
            !should_schedule_seasonal_refill_on_refresh_in(
                &db,
                "alice",
                &make_summary("halloween", ContextualMixKind::Seasonal, 20),
                dec_15,
            )
            .await
        );
        // ...false for non-seasonal mix...
        assert!(
            !should_schedule_seasonal_refill_on_refresh_in(
                &db,
                "alice",
                &make_summary("december_jazz", ContextualMixKind::Moment, 5),
                dec_15,
            )
            .await
        );

        // Fill december_jazz to 5/5: refresh hook must now return false.
        for idx in 2..5 {
            sqlx::query(
                "INSERT INTO discovery_tracks \
                    (id, title, artist, album, path, folder_id, profile, status, pack_slug) \
                 VALUES (?, ?, 'Miles', 'Winter', ?, ?, 'Seasonal:december_jazz', 'Pending', 'december_jazz')",
            )
            .bind(format!("dj-{idx}"))
            .bind(format!("Track {idx}"))
            .bind(format!("/music/alice/Discovery/Seasonal/december_jazz/{idx}.flac"))
            .bind(&folder_id)
            .execute(&db)
            .await
            .unwrap();
        }
        assert!(
            !should_schedule_seasonal_refill_on_refresh_in(
                &db,
                "alice",
                &make_summary("december_jazz", ContextualMixKind::Seasonal, 5),
                dec_15,
            )
            .await
        );

        // With discovery_seasonal_enabled = false, even an underfilled active pack returns false.
        UserSettings::upsert_in(
            &db,
            "alice",
            UpdateUserSettings {
                discovery_seasonal_enabled: Some(false),
                ..Default::default()
            },
        )
        .await
        .unwrap();
        assert!(
            !should_schedule_seasonal_refill_on_refresh_in(
                &db,
                "alice",
                &make_summary("winter_holiday", ContextualMixKind::Seasonal, 25),
                dec_15,
            )
            .await
        );
    }

    #[test]
    fn prune_pending_generation_profiles_drops_disabled_profiles_and_clears_when_discovery_disabled(
    ) {
        use super::{
            pending_generation_profiles_for, prune_pending_generation_profiles,
            queue_pending_generation_profiles,
        };
        use shared::recommendation::DiscoveryProfile;

        let uid = format!("test-prune-pending-{}", uuid::Uuid::new_v4());
        queue_pending_generation_profiles(
            &uid,
            vec![
                DiscoveryProfile::Conservative,
                DiscoveryProfile::Balanced,
                DiscoveryProfile::Adventurous,
            ],
        );

        prune_pending_generation_profiles(
            &uid,
            true,
            &[DiscoveryProfile::Conservative, DiscoveryProfile::Adventurous],
        );
        assert_eq!(
            pending_generation_profiles_for(&uid),
            vec![DiscoveryProfile::Conservative, DiscoveryProfile::Adventurous]
        );

        prune_pending_generation_profiles(&uid, true, &[DiscoveryProfile::Balanced]);
        assert!(pending_generation_profiles_for(&uid).is_empty());

        queue_pending_generation_profiles(
            &uid,
            vec![DiscoveryProfile::Conservative, DiscoveryProfile::Balanced],
        );
        prune_pending_generation_profiles(
            &uid,
            false,
            &[DiscoveryProfile::Conservative, DiscoveryProfile::Balanced],
        );
        assert!(pending_generation_profiles_for(&uid).is_empty());
    }

    #[tokio::test]
    async fn filter_live_enabled_profiles_respects_live_settings() {
        use super::filter_live_enabled_profiles_in;
        use crate::models::user_settings::{UpdateUserSettings, UserSettings};
        use shared::recommendation::DiscoveryProfile;

        let db = crate::db::test_db::migrated().await;
        let uid = format!("test-live-filter-{}", uuid::Uuid::new_v4());
        crate::core::folder_of(&db, &uid).await;
        UserSettings::upsert_in(
            &db,
            &uid,
            UpdateUserSettings {
                discovery_enabled: Some(true),
                discovery_profiles: Some("Balanced".into()),
                ..Default::default()
            },
        )
        .await
        .unwrap();

        let filtered = filter_live_enabled_profiles_in(
            &db,
            &uid,
            vec![
                DiscoveryProfile::Conservative,
                DiscoveryProfile::Balanced,
                DiscoveryProfile::Balanced,
                DiscoveryProfile::Adventurous,
            ],
        )
        .await;
        assert_eq!(filtered, vec![DiscoveryProfile::Balanced]);

        UserSettings::upsert_in(
            &db,
            &uid,
            UpdateUserSettings {
                discovery_enabled: Some(false),
                ..Default::default()
            },
        )
        .await
        .unwrap();

        let disabled = filter_live_enabled_profiles_in(
            &db,
            &uid,
            vec![DiscoveryProfile::Balanced],
        )
        .await;
        assert!(disabled.is_empty());
    }

    #[test]
    fn rolling_batches_stop_at_ten_and_move_past_an_empty_search_page() {
        use super::RollingBatch;
        use shared::navidrome::ProfileGenerationStats;

        for (pending, misses, attempts) in [(0, 0, 1), (9, 0, 1), (0, 3, 1), (9, 3, 2)] {
            let mut stats = ProfileGenerationStats {
                target: 10 - pending,
                ..Default::default()
            };
            // After the initial misses every candidate can be downloaded and imported.
            while let Some(batch) = RollingBatch::next(&stats) {
                let mut queued = 0;
                for _ in 0..batch.fetch_count() {
                    if !batch.can_queue(queued) {
                        break;
                    }
                    stats.candidates_tried += 1;
                    if stats.candidates_tried <= misses {
                        stats.search_misses += 1;
                    } else {
                        queued += 1;
                    }
                }
                stats.attempts += 1;
                if queued == 0 && !batch.retry_empty(0, stats.search_misses) {
                    break;
                }
                stats.imports_succeeded += queued as u32;
            }
            assert_eq!(pending + stats.imports_succeeded, 10);
            assert_eq!(stats.candidates_tried, stats.target + misses);
            assert_eq!(stats.attempts, attempts);
        }
    }

    #[test]
    fn rolling_retries_only_fill_open_slots_and_stop_on_service_errors_or_attempt_limit() {
        use super::RollingBatch;
        use shared::navidrome::ProfileGenerationStats;

        let mut stats = ProfileGenerationStats {
            target: 10,
            imports_succeeded: 9,
            search_misses: 3,
            attempts: 1,
            ..Default::default()
        };
        let batch = RollingBatch::next(&stats).unwrap();
        assert!(batch.can_queue(0));
        assert!(!batch.can_queue(1));
        assert!(!batch.retry_empty(0, stats.search_misses));
        assert!(batch.retry_empty(1, stats.search_misses));
        stats.attempts = 3;
        assert!(RollingBatch::next(&stats).is_none());
    }

    #[test]
    fn should_regenerate_stale_batch_detects_over_60_pct_seen_and_prevents_loops() {
        // 19 of 30 (63%) skipped as seen with fewer queued than remaining -> regenerate.
        assert!(super::should_regenerate_stale_batch(30, 19, 4, 10, false));
        // Exactly 60% (18 of 30) with non-zero queued -> do not regenerate yet.
        assert!(!super::should_regenerate_stale_batch(30, 18, 4, 10, false));
        // Zero queued after skipping at least one seen row -> regenerate even if <= 60%.
        assert!(super::should_regenerate_stale_batch(10, 2, 0, 5, false));
        // Already satisfied remaining target -> no regen needed.
        assert!(!super::should_regenerate_stale_batch(30, 20, 10, 10, false));
        // Already regenerated once -> strictly bounded, never loop.
        assert!(!super::should_regenerate_stale_batch(30, 30, 0, 10, true));
        // Empty batch -> handled by empty-pool branch.
        assert!(!super::should_regenerate_stale_batch(0, 0, 0, 10, false));
    }

    #[tokio::test]
    async fn queued_tracks_guard_releases_all_claims_and_cancels_on_early_drop() {
        use super::{PendingClaimGuard, QueuedTracksGuard};
        use crate::server_fns::download::test_support::StubBackend;

        let stub_backend = StubBackend::new(vec![]);
        let backend: Arc<dyn DownloadBackend> = stub_backend.clone();
        let registry = TransferRegistry::global();

        let t1 = queued_track(
            vec![item("peer_guard_1", "Song 1", "guard/01.flac")],
            &backend,
        );
        let t2 = queued_track(
            vec![item("peer_guard_2", "Song 2", "guard/02.flac")],
            &backend,
        );
        let k1 = t1.key.clone();
        let k2 = t2.key.clone();

        // Simulate a `?` DB error or panic dropping the guard before Phase 3 completes.
        {
            let mut guard = QueuedTracksGuard::new(Arc::clone(&backend));
            guard.push(t1);
            guard.push(t2);
            let probe = batch("probe-other-user");
            assert!(
                registry.claim(&[k1.clone(), k2.clone()], &probe).claimed.is_empty(),
                "both keys must be held while QueuedTracksGuard is alive"
            );
        }

        // Synchronous Drop must have released both claims immediately.
        let probe = batch("probe-after-drop");
        let reclaimed = registry.claim(&[k1.clone(), k2.clone()], &probe);
        assert_eq!(
            reclaimed.claimed.len(),
            2,
            "dropping QueuedTracksGuard early must release all TransferRegistry claims"
        );
        registry.release_batch(&probe.owner);

        // Give the spawned best-effort cancellation task a moment to run.
        tokio::task::yield_now().await;
        tokio::time::sleep(std::time::Duration::from_millis(20)).await;
        let cancelled = stub_backend.cancelled();
        assert!(
            cancelled
                .iter()
                .any(|c| c.peer == "peer_guard_1" && c.id == "t-guard/01.flac"),
            "expected best-effort cancel for t1, got {cancelled:?}"
        );
        assert!(
            cancelled
                .iter()
                .any(|c| c.peer == "peer_guard_2" && c.id == "t-guard/02.flac"),
            "expected best-effort cancel for t2, got {cancelled:?}"
        );

        // Also verify PendingClaimGuard releases a mid-enqueue claim on drop.
        let k3 = transfer_key(backend.id(), "peer_guard_3", "guard/03.flac");
        let b3 = batch("mid-enqueue");
        assert_eq!(registry.claim(std::slice::from_ref(&k3), &b3).claimed.len(), 1);
        {
            let _pending = PendingClaimGuard::new(k3.clone(), b3.owner.clone());
        }
        let reclaimed3 = registry.claim(std::slice::from_ref(&k3), &probe);
        assert_eq!(reclaimed3.claimed.len(), 1);
        registry.release_batch(&probe.owner);
    }
}
