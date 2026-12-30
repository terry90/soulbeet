//! Discovery for one user: its runs, its pending tracks and their expiry, and keeping or
//! removing a pending track. The web UI's server functions and the MCP tools call the same code.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;

use async_trait::async_trait;
use chrono::{DateTime, Datelike, Duration, NaiveDate, NaiveDateTime, Utc};
use shared::failure::{Failure, FailureCode, RetryAdvice, Stage, UserAction, UserActionCode};
use shared::navidrome::{
    DiscoveryProgress, DiscoveryStatus, DiscoveryTrack, GenerationStatus, LastRun, ProfilePhase,
    ProfileProgress,
};
use shared::recommendation::{
    CalendarWindow, ContextualMixDefinition, ContextualMixKind, DiscoveryProfile,
};
use soulbeet::navidrome::NavidromeClient;
use soulbeet::ImportedItem;
use sqlx::SqlitePool;
use tracing::{debug, info, warn};

use crate::auth::{UserCtx, UserId};
use crate::core::database_failure;
use crate::core::delete_guard::paths;
use crate::core::delete_guard::staging::{
    claim_removal_in, remove_claimed_with_mbid_in, remove_staged_in, StagedOutcome,
};
use crate::core::delete_guard::{forget_detached, Origin};
use crate::core::folders::folder_not_found;
use crate::core::index::library_songs;
use crate::core::library::{known_roots_in, navidrome_failure, place_in, NavidromePlace};
use crate::import_queue::ImportQueue;
use crate::models::contextual::ContextualMixDefinitionRow;
use crate::models::discovery_history::DiscoveryHistoryRow;
use crate::models::discovery_playlist::DiscoveryTrackRow;
use crate::models::engine_report::EngineReportRow;
use crate::models::folder::Folder;
use crate::models::user_settings::UserSettings;

/// How a promote treats an earlier copy of the song in the library.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Replace {
    /// beets may replace it, through the delete guard with this origin.
    Guarded(Origin),
    /// beets skips a song the library has: the promote ends `import_already_in_library`.
    Never,
}

/// What discovery does outside Soulful's database, so tests run it on stand-ins.
#[async_trait]
pub(crate) trait DiscoveryEffects: Send + Sync {
    /// Records `progress` as `user`'s run by claim_run's rule.
    async fn claim(&self, user: &UserId, progress: DiscoveryProgress) -> Result<(), Failure>;
    /// `user`'s last recorded run.
    async fn current(&self, user: &UserId) -> Option<DiscoveryProgress>;
    /// Runs the generation for `user` in its own task and records its end.
    fn generate(&self, user: &UserId);
    /// Starts targeted rolling generation for newly enabled empty profiles, or queues them if a
    /// discovery run is already active for `user`.
    async fn start_targeted_rolling(&self, _user: &UserId, _profiles: Vec<DiscoveryProfile>) {}
    /// Has Navidrome scan a seasonal song that moved into the library.
    fn scan_kept_seasonal(&self, user: &UserId) {
        crate::core::scan::spawn_quick_scan(user.clone());
    }
    /// Looks for another song for the seasonal mix `removed` was taken out of, if it was in one.
    fn refill_season(&self, user: &UserId, removed: &DiscoveryTrack) {
        if let Some(slug) = (removed.pack_slug.as_deref().map(str::trim)).filter(|s| !s.is_empty())
        {
            crate::server_fns::discovery::schedule_seasonal_refill(user.to_string(), slug.into());
        }
    }
    /// Imports `src` into the library folder `target` for `actor` and waits for it.
    async fn import(
        &self,
        src: &Path,
        target: &Path,
        actor: &UserId,
        replace: Replace,
    ) -> Result<Option<PathBuf>, Failure>;
}

pub(crate) fn generation_running() -> Failure {
    Failure::new(
        FailureCode::AlreadyRunning,
        Stage::Input,
        RetryAdvice::NotRetryable,
        "Discovery generation already in progress",
    )
}

pub(crate) fn discovery_disabled() -> Failure {
    Failure::new(
        FailureCode::InvalidInput,
        Stage::Input,
        RetryAdvice::NotRetryable,
        "Discovery is not enabled",
    )
}

pub(crate) fn seasonal_disabled() -> Failure {
    Failure::new(
        FailureCode::InvalidInput,
        Stage::Input,
        RetryAdvice::NotRetryable,
        "Seasonal mixes are disabled",
    )
}

pub(crate) fn choose_discovery_folder() -> UserAction {
    UserAction::new(
        UserActionCode::AddFolder,
        "Set your library folder",
        "Settings > My Library",
    )
}

/// The user's settings name no discovery folder.
pub(crate) fn discovery_folder_required() -> Failure {
    Failure::new(
        FailureCode::FolderRequired,
        Stage::Input,
        RetryAdvice::NeedsUser,
        "No download folder configured for discovery",
    )
    .with_user_action(choose_discovery_folder())
}

fn discovery_track_not_found() -> Failure {
    Failure::new(
        FailureCode::UnknownHandle,
        Stage::Input,
        RetryAdvice::NotRetryable,
        "Discovery track not found",
    )
}

/// Another call holds the track or ended it (D16).
pub(crate) fn track_not_pending() -> Failure {
    Failure::new(
        FailureCode::ExpiredHandle,
        Stage::Input,
        RetryAdvice::NotRetryable,
        "Track is no longer pending (already promoted, removed, or being promoted)",
    )
}

/// Whether `f`, from a promote or a staging removal, is `track_not_pending`: the only
/// expired_handle either gives.
pub(crate) fn is_not_pending(f: &Failure) -> bool {
    f.code == FailureCode::ExpiredHandle
}

pub(crate) fn promote_file_gone() -> Failure {
    Failure::new(
        FailureCode::ImportFilesGone,
        Stage::Import,
        RetryAdvice::NotRetryable,
        "The downloaded file is gone",
    )
}

/// A promote task that panicked, coded like a panicked import job.
fn promote_stopped(e: &tokio::task::JoinError) -> Failure {
    Failure::new(
        FailureCode::ImportBeetsFailed,
        Stage::Import,
        RetryAdvice::SameSourceLater,
        format!("Promote stopped: {e}"),
    )
}

/// Records `progress` as `user_id`'s run unless one is still running, in which case nothing
/// changes. The caller holds the lock of `runs`, so two starts cannot both pass.
pub(crate) fn claim_run(
    runs: &mut HashMap<String, DiscoveryProgress>,
    user_id: &str,
    progress: DiscoveryProgress,
) -> Result<(), Failure> {
    if runs.get(user_id).is_some_and(|p| !p.is_terminal()) {
        return Err(generation_running());
    }
    runs.insert(user_id.to_string(), progress);
    Ok(())
}

/// The profiles a settings value names, the default profile when it names none.
pub(crate) fn parse_profiles(s: &str) -> Vec<DiscoveryProfile> {
    let mut profiles = Vec::new();
    for part in s.split(',') {
        if let Ok(p) = part.trim().parse() {
            profiles.push(p);
        }
    }
    if profiles.is_empty() {
        profiles.push(DiscoveryProfile::default());
    }
    profiles
}

/// `p` while it is shown: a run that ended is not shown once more than 5 whole minutes have
/// passed since it ended.
pub(crate) fn current_progress(
    p: &DiscoveryProgress,
    now: DateTime<Utc>,
) -> Option<DiscoveryProgress> {
    if p.is_terminal() {
        if let Some(completed_at) = &p.completed_at {
            if let Ok(ts) = DateTime::parse_from_rfc3339(completed_at) {
                if now.signed_duration_since(ts).num_minutes() > 5 {
                    return None;
                }
            }
        }
    }
    Some(p.clone())
}

/// Fallback lifetime in days for a seasonal track whose pack slug is unknown or has no calendar
/// window or persisted expiry timestamp.
const SEASONAL_FALLBACK_LIFETIME_DAYS: i64 = 30;

fn parse_created_at(raw: &str) -> Option<DateTime<Utc>> {
    DateTime::parse_from_rfc3339(raw)
        .map(|t| t.with_timezone(&Utc))
        .or_else(|_| {
            NaiveDateTime::parse_from_str(raw, "%Y-%m-%d %H:%M:%S").map(|naive| naive.and_utc())
        })
        .ok()
}

fn parse_expiry_timestamp(raw: &str) -> Option<DateTime<Utc>> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return None;
    }
    DateTime::parse_from_rfc3339(trimmed)
        .map(|t| t.with_timezone(&Utc))
        .or_else(|_| {
            NaiveDateTime::parse_from_str(trimmed, "%Y-%m-%d %H:%M:%S")
                .map(|naive| naive.and_utc())
        })
        .ok()
        .or_else(|| {
            NaiveDate::parse_from_str(trimmed, "%Y-%m-%d")
                .ok()
                .and_then(|d| d.and_hms_opt(0, 0, 0))
                .map(|naive| naive.and_utc())
        })
}

fn calendar_window_expiry(
    window: &CalendarWindow,
    created: DateTime<Utc>,
) -> Option<DateTime<Utc>> {
    let (_, _, exp) = window.cycle_dates(created.year(), created.month(), created.day())?;
    let ts = parse_expiry_timestamp(&exp)?;
    // Date-only expiries parse at 00:00:00Z; when cleanup_grace_days == 0, advance to the
    // following midnight so tracks staged on the final active day do not expire same-day.
    if window.cleanup_grace_days == 0 {
        Some(ts + Duration::days(1))
    } else {
        Some(ts)
    }
}

/// A missing entry means no end is known. A failed read must never authorize removal.
#[derive(Debug, Default)]
pub(crate) struct SeasonalExpiryLookup {
    by_track: HashMap<String, DateTime<Utc>>,
}

impl SeasonalExpiryLookup {
    pub(crate) async fn load_for_tracks_in(
        db: &SqlitePool,
        user_id: &str,
        tracks: &[DiscoveryTrack],
    ) -> Self {
        let ids: Vec<_> = tracks
            .iter()
            .filter(|t| t.pack_slug.as_deref().is_some_and(|s| !s.trim().is_empty()))
            .map(|t| t.id.as_str())
            .collect();
        if ids.is_empty() {
            return Self::default();
        }
        let snapshot = async {
            ContextualMixDefinitionRow::seed_builtins_in(db).await?;
            Self::read_in(db, user_id, &ids).await
        };
        snapshot.await.unwrap_or_else(|e| {
            warn!("Could not read when the seasons of {user_id} end: {e}");
            Self::default()
        })
    }

    /// The listing and the final removal check use the same snapshot query. Only
    /// the latter holds a write transaction, and only for the song being claimed.
    async fn read_in<'a>(
        db: impl sqlx::Executor<'a, Database = sqlx::Sqlite>,
        user_id: &str,
        ids: &[&str],
    ) -> Result<Self, String> {
        #[derive(sqlx::FromRow)]
        struct Season {
            id: String,
            created_at: String,
            retired_mix_expires_at: Option<String>,
            expires_at: Option<String>,
            calendar_window: Option<sqlx::types::Json<CalendarWindow>>,
            kind: Option<String>,
            enabled_override: Option<bool>,
            discovery_seasonal_enabled: Option<bool>,
        }
        let rows = sqlx::query_as::<_, Season>(
            "SELECT t.id, t.created_at, t.retired_mix_expires_at, s.expires_at,
                    d.calendar_window, d.kind, s.enabled_override, u.discovery_seasonal_enabled
             FROM discovery_tracks t JOIN folders f ON f.id = t.folder_id
             LEFT JOIN contextual_mix_states s ON s.user_id = f.user_id AND s.slug = t.pack_slug
             LEFT JOIN contextual_mix_definitions d ON d.slug = t.pack_slug
                AND (d.owner_user_id IS NULL OR d.owner_user_id = f.user_id)
             LEFT JOIN user_settings u ON u.user_id = f.user_id
             WHERE f.user_id = ? AND t.id IN (SELECT value FROM json_each(?))",
        )
        .bind(user_id)
        .bind(sqlx::types::Json(ids))
        .fetch_all(db)
        .await
        .map_err(|e| e.to_string())?;
        let mut lookup = Self::default();
        for row in rows {
            let created = parse_created_at(&row.created_at);
            let end = if let Some(saved) = row.retired_mix_expires_at {
                parse_expiry_timestamp(&saved)
            } else if row.kind.as_deref() == Some("seasonal") && row.calendar_window.is_none() {
                // Turning off an undated mix restores the 30 days from download,
                // even if an earlier calendar left a different playlist deadline.
                if row.discovery_seasonal_enabled.unwrap_or(true)
                    && row.enabled_override != Some(false)
                {
                    continue;
                }
                Self::deadline(created, None, None)
            } else {
                Self::deadline(
                    created,
                    row.expires_at.as_deref().and_then(parse_expiry_timestamp),
                    row.calendar_window.as_deref(),
                )
            };
            if let Some(end) = end {
                lookup.by_track.insert(row.id, end);
            }
        }
        Ok(lookup)
    }

    fn deadline(
        created: Option<DateTime<Utc>>,
        state_ts: Option<DateTime<Utc>>,
        window: Option<&CalendarWindow>,
    ) -> Option<DateTime<Utc>> {
        let Some(created) = created else {
            return state_ts;
        };
        let window_ts = window.and_then(|window| calendar_window_expiry(window, created));

        // An end more than 180 days away belongs to another year's season. A song made inside its
        // window is in this one however long it is, and a mix that is gone has no next one.
        let max_cycle_horizon = created + Duration::days(180);
        let made_in_window = window.is_some_and(|w| w.is_active(created.month(), created.day()));
        let fresh_state_ts = state_ts
            .filter(|&ts| ts > created && (ts <= max_cycle_horizon || window.is_none()));
        let in_cycle_window_ts = window_ts.filter(|&w| w <= max_cycle_horizon || made_in_window);
        match (fresh_state_ts, in_cycle_window_ts) {
            (Some(s), Some(w)) => Some(s.max(w)),
            (Some(s), None) => Some(s),
            (None, Some(w)) => Some(w),
            (None, None) => {
                window_ts.or_else(|| Some(created + Duration::days(SEASONAL_FALLBACK_LIFETIME_DAYS)))
            }
        }
    }
}

/// The moment the automation expires `track`, accounting for seasonal packs via `seasonal`:
/// - A deleted mix leaves each staged song its own last deadline.
/// - For other seasonal tracks, compares `contextual_mix_states.expires_at` (ignoring stale
///   timestamps at or before `track.created_at`) against the mix definition's `CalendarWindow`
///   end + `cleanup_grace_days` for the track's creation cycle, taking the later of the two when
///   both are valid, and falling back to 30 days if the slug is unknown. `None` while the mix has
///   no calendar and is on, or its season cannot be read.
/// - Otherwise uses `track.created_at` plus its rolling profile's lifetime in days (default 7).
pub(crate) fn expires_at_with_seasonal(
    track: &DiscoveryTrack,
    lifetime_days: &HashMap<String, u32>,
    seasonal: &SeasonalExpiryLookup,
) -> Option<DateTime<Utc>> {
    if track
        .pack_slug
        .as_deref()
        .is_some_and(|s| !s.trim().is_empty())
    {
        return seasonal.by_track.get(&track.id).copied();
    }
    let created = parse_created_at(&track.created_at)?;
    let days = lifetime_of(lifetime_days, &track.profile);
    created.checked_add_signed(Duration::days(days.into()))
}

/// Preserve the last deadline even if an interrupted import returns to Pending.
pub(crate) async fn save_mix_deadlines_in(
    conn: &mut sqlx::SqliteConnection,
    mix: &ContextualMixDefinition,
) -> Result<HashMap<String, Option<String>>, String> {
    let mut ends = HashMap::new();
    if mix.kind != ContextualMixKind::Seasonal {
        return Ok(ends);
    }
    let rows =
        DiscoveryTrackRow::staged_dates_in(conn, &mix.slug, mix.owner_user_id.as_deref()).await?;
    for (id, user, created, stored) in rows {
        let window = mix.calendar_window.as_ref();
        let saved = stored.as_deref().and_then(parse_expiry_timestamp);
        let deadline = SeasonalExpiryLookup::deadline(
            parse_created_at(&created),
            saved.filter(|_| window.is_some()),
            window,
        );
        sqlx::query("UPDATE discovery_tracks SET retired_mix_expires_at = ? WHERE id = ?")
            .bind(deadline.map(|end| end.to_rfc3339()))
            .bind(id)
            .execute(&mut *conn)
            .await
            .map_err(|e| e.to_string())?;
        // The playlist stays until its last song expires. Each song keeps its own date.
        let end = deadline
            .filter(|_| window.is_some())
            .map(|end| end.format("%Y-%m-%d").to_string());
        let latest = ends.entry(user).or_default();
        if end > *latest {
            *latest = end;
        }
    }
    Ok(ends)
}

/// The songs `user_id` put in the library from a seasonal mix whose season still runs: they stay
/// in that mix. One whose import still runs is Promoting.
pub(crate) async fn kept_this_season_in(
    db: &SqlitePool,
    user_id: &str,
    now: DateTime<Utc>,
) -> Result<Vec<DiscoveryTrack>, String> {
    let mut kept = DiscoveryTrackRow::kept_seasonal_for_user_in(db, user_id).await?;
    let seasonal = SeasonalExpiryLookup::load_for_tracks_in(db, user_id, &kept).await;
    kept.retain(|track| {
        expires_at_with_seasonal(track, &HashMap::new(), &seasonal).is_none_or(|end| now < end)
    });
    Ok(kept)
}

/// Whether a song of kept_this_season_in is still where its row says.
pub(crate) async fn kept_file_exists(track: &DiscoveryTrack) -> bool {
    track.status == DiscoveryStatus::Promoting
        || matches!(tokio::fs::try_exists(&track.path).await, Ok(true))
}

/// How many songs the seasonal mix `slug` has in `folder_id` of `user_id`: the staged ones, and
/// those the listener kept and still has. A kept song needs no other one in its place.
pub(crate) async fn seasonal_pack_size_in(
    db: &SqlitePool,
    user_id: &str,
    folder_id: &str,
    slug: &str,
    now: DateTime<Utc>,
) -> Result<usize, String> {
    let mut size = DiscoveryTrackRow::get_pending_by_folder_and_pack_in(db, folder_id, slug)
        .await?
        .len();
    for track in kept_this_season_in(db, user_id, now).await? {
        if track.pack_slug.as_deref() == Some(slug) && kept_file_exists(&track).await {
            size += 1;
        }
    }
    Ok(size)
}

/// `profile`'s lifetime in days in `lifetime_days`, 7 when it has none.
pub(crate) fn lifetime_of(lifetime_days: &HashMap<String, u32>, profile: &str) -> u32 {
    lifetime_days.get(profile).copied().unwrap_or(7)
}

#[cfg(test)]
pub(crate) async fn expire_in(
    db: &SqlitePool,
    queue: &ImportQueue,
    folder: &Folder,
    lifetime_days: &HashMap<String, u32>,
    now: DateTime<Utc>,
    expirable: &HashSet<String>,
) -> Result<u32, String> {
    expire_checked_in(db, queue, folder, lifetime_days, now, expirable, None).await
}

enum ExpiryRating {
    Unchecked,
    FileGone,
    Confirmed(u8),
}

/// A listener can pause Discovery or change review and rating rules while we wait.
/// Recheck and claim together, with no network or file operations under the write lock.
async fn claim_expired_in(
    db: &SqlitePool,
    user_id: &str,
    track: &DiscoveryTrack,
    now: DateTime<Utc>,
    rating: ExpiryRating,
) -> Result<bool, String> {
    let mut tx = db
        .begin_with("BEGIN IMMEDIATE")
        .await
        .map_err(|e| e.to_string())?;
    let settings = UserSettings::read(&mut *tx, user_id).await?;
    if !settings.discovery_enabled {
        return Ok(false);
    }
    if settings.external_rating_sync_enabled {
        match rating {
            ExpiryRating::Unchecked => return Ok(false),
            ExpiryRating::Confirmed(r)
                if r >= settings.discovery_promote_threshold && Some(r) != track.rating =>
            {
                return Ok(false);
            }
            _ => {}
        }
    }
    let seasonal = if track
        .pack_slug
        .as_deref()
        .is_some_and(|s| !s.trim().is_empty())
    {
        SeasonalExpiryLookup::read_in(&mut *tx, user_id, &[&track.id]).await?
    } else {
        SeasonalExpiryLookup::default()
    };
    if expires_at_with_seasonal(track, &settings.parse_lifetime_days(), &seasonal)
        .is_none_or(|end| now < end)
    {
        return Ok(false);
    }
    // Only the exact file and song whose rating was checked can be removed.
    let claimed = sqlx::query(
        "UPDATE discovery_tracks SET status = 'Removing'
         WHERE id = ? AND status = 'Pending' AND folder_id = ? AND path = ?
           AND song_id IS ? AND pack_slug IS ? AND created_at = ? AND profile = ?
           AND folder_id IN (SELECT id FROM folders WHERE user_id = ?)",
    )
    .bind(&track.id)
    .bind(&track.folder_id)
    .bind(&track.path)
    .bind(&track.song_id)
    .bind(&track.pack_slug)
    .bind(&track.created_at)
    .bind(&track.profile)
    .bind(user_id)
    .execute(&mut *tx)
    .await
    .map_err(|e| e.to_string())?;
    tx.commit().await.map_err(|e| e.to_string())?;
    Ok(claimed.rows_affected() == 1)
}

/// Removes, as expired, each pending track of `folder` in `expirable` whose
/// expires_at is at or before `now`. `expirable` is what the cycle's rating sync found not rated
/// to keep (SyncReport::expirable): any other track waits for a sync that tells. A track that
/// cannot be removed is logged and stays. The number expired.
pub(crate) async fn expire_checked_in(
    db: &SqlitePool,
    queue: &ImportQueue,
    folder: &Folder,
    lifetime_days: &HashMap<String, u32>,
    now: DateTime<Utc>,
    expirable: &HashSet<String>,
    rating_check: Option<(&crate::core::delete_guard::Guard<'_>, u8)>,
) -> Result<u32, String> {
    let pending = DiscoveryTrackRow::get_pending_by_folder_in(db, &folder.id).await?;
    let seasonal = SeasonalExpiryLookup::load_for_tracks_in(db, &folder.user_id, &pending).await;
    let mut expired = 0;
    let mut expired_song_ids: Vec<String> = Vec::new();
    for track in &pending {
        if !expirable.contains(&track.id) {
            continue;
        }
        let Some(expires) = expires_at_with_seasonal(track, lifetime_days, &seasonal) else {
            continue;
        };
        if now < expires {
            continue;
        }
        let _rating = crate::core::ratings::lock_rating(&track.id).await;
        // Reconciliation and other users' syncs may have taken minutes since
        // this track was listed. An unindexed file or unreadable rating must
        // wait. A staged file already gone has no audio left to protect.
        let rating = match rating_check {
            None => ExpiryRating::Unchecked,
            Some(_) if matches!(tokio::fs::try_exists(&track.path).await, Ok(false)) => {
                ExpiryRating::FileGone
            }
            Some((guard, threshold)) => {
                let Some(song_id) = track.song_id.as_deref().filter(|id| !id.is_empty()) else {
                    continue;
                };
                let actor = UserId::new(&folder.user_id);
                match crate::core::ratings::confirmed_rating(guard, &actor, track, song_id).await {
                    Ok(Some(rating)) if rating < threshold || Some(rating) == track.rating => {
                        ExpiryRating::Confirmed(rating)
                    }
                    Ok(_) => continue,
                    Err(f) => {
                        warn!(
                            "Could not confirm rating before expiring {}: {}",
                            track.id,
                            crate::core::logged(&f)
                        );
                        continue;
                    }
                }
            }
        };
        match claim_expired_in(db, &folder.user_id, track, now, rating).await {
            Ok(true) => {}
            Ok(false) => continue,
            Err(e) => {
                warn!("Could not verify expiry for {}: {e}", track.id);
                continue;
            }
        }
        match remove_claimed_with_mbid_in(db, queue, track, folder, StagedOutcome::Expired, None)
            .await
        {
            Ok(()) => {
                expired += 1;
                if let Some(sid) = track
                    .song_id
                    .as_deref()
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                {
                    expired_song_ids.push(sid.to_string());
                }
            }
            Err(f) => warn!(
                "Could not expire {} for user {}: {}",
                track.title,
                folder.user_id,
                crate::core::logged(&f)
            ),
        }
    }
    if expired > 0 {
        let user = UserId::new(&folder.user_id);
        crate::core::scan::spawn_quick_scan(user.clone());
        for sid in &expired_song_ids {
            crate::events::notify_user(
                &user,
                &[shared::events::StateDomain::Curation],
                Some(shared::events::CurationPatch {
                    song_id: sid.clone(),
                    starred: None,
                    rating: None,
                    dropped: Some(true),
                    kept: None,
                }),
                Some(sid.clone()),
            );
        }
        let mut domains = vec![
            shared::events::StateDomain::Discovery,
            shared::events::StateDomain::Library,
            shared::events::StateDomain::Mixes,
            shared::events::StateDomain::Playlists,
        ];
        if expired_song_ids.is_empty() {
            domains.push(shared::events::StateDomain::Curation);
        }
        crate::events::notify_user(&user, &domains, None, None);
    }
    Ok(expired)
}

/// Removes (remove_staged_in) the staged file of each pending track in every folder of the
/// account `user_id`, before that account is deleted: its folders and tracks go with it, and no
/// expiry would find those files again. A track that cannot be removed is logged and keeps its
/// file, as in expire_in.
pub(crate) async fn remove_staged_of_user_in(
    db: &SqlitePool,
    queue: &ImportQueue,
    user_id: &str,
) -> Result<(), Failure> {
    let folders = (Folder::get_all_by_user_in(db, user_id).await)
        .map_err(|e| database_failure(Stage::Delete, e))?;
    for folder in &folders {
        let pending = (DiscoveryTrackRow::get_pending_by_folder_in(db, &folder.id).await)
            .map_err(|e| database_failure(Stage::Delete, e))?;
        for track in &pending {
            match remove_staged_in(db, queue, track, folder, StagedOutcome::Removed).await {
                Ok(()) => {}
                Err(f) if is_not_pending(&f) => debug!(
                    "{} of user {user_id} is no longer pending, so its file stays",
                    track.title
                ),
                Err(f) => warn!(
                    "Could not remove {} of user {user_id}, whose account is being deleted: {}",
                    track.title,
                    crate::core::logged(&f)
                ),
            }
        }
    }
    Ok(())
}

/// Checks that `ctx` can start a run (discovery on, a discovery folder chosen), claims it on
/// `effects` with each selected profile waiting, or skipped when it already holds its track
/// count of pending tracks, and starts the generation. The progress claimed.
pub(crate) async fn start_in(
    db: &SqlitePool,
    effects: &dyn DiscoveryEffects,
    ctx: &UserCtx,
) -> Result<DiscoveryProgress, Failure> {
    let settings = crate::core::settings::get_in(db, ctx).await?;
    if !settings.discovery_enabled {
        return Err(discovery_disabled());
    }
    let selected_profiles = parse_profiles(&settings.discovery_profiles);
    let track_counts = settings.parse_track_counts();
    let folder = Folder::get_for_user_in(db, &ctx.user_id)
        .await
        .map_err(|e| database_failure(Stage::Input, e))?
        .ok_or_else(discovery_folder_required)?;
    let folder_id = folder.id.as_str();
    let mut profiles = Vec::new();
    for profile in &selected_profiles {
        let profile = profile.to_string();
        let target = track_counts.get(&profile).copied().unwrap_or(10) as usize;
        let existing =
            DiscoveryTrackRow::get_pending_by_folder_and_profile_in(db, folder_id, &profile)
                .await
                .map(|v| v.len())
                .unwrap_or(0);
        let phase = match target.saturating_sub(existing) {
            0 => ProfilePhase::Skipped,
            _ => ProfilePhase::Waiting,
        };
        profiles.push(ProfileProgress {
            profile,
            phase,
            current: 0,
            total: 0,
        });
    }
    let progress = DiscoveryProgress {
        status: GenerationStatus::Running,
        profiles,
        started_at: Some(Utc::now().to_rfc3339()),
        ..Default::default()
    };
    // Claimed before the generation starts, so its first progress update finds the run.
    effects.claim(&ctx.id(), progress.clone()).await?;
    effects.generate(&ctx.id());
    Ok(progress)
}

/// What get_discovery shows of a user's discovery.
pub(crate) struct Overview {
    pub settings: UserSettings,
    /// The discovery folder, when the settings name one of the user's own folders.
    pub folder: Option<Folder>,
    /// Its pending tracks, each with when it expires, soonest first; those without an end last.
    pub pending: Vec<(DiscoveryTrack, Option<DateTime<Utc>>)>,
    /// The current run, or one that ended in the last 5 minutes.
    pub run: Option<DiscoveryProgress>,
    /// The latest recommendation run, as the Discovery page shows it. The automatic cycle's
    /// runs have no `run`, so this is the only place their outcome shows.
    pub last_run: Option<LastRun>,
}

/// `ctx`'s discovery: settings, folder, pending tracks, current run and last recommendation run.
pub(crate) async fn overview_in(
    db: &SqlitePool,
    effects: &dyn DiscoveryEffects,
    ctx: &UserCtx,
) -> Result<Overview, Failure> {
    let settings = crate::core::settings::get_in(db, ctx).await?;
    let folder = Folder::get_for_user_in(db, &ctx.user_id)
        .await
        .map_err(|e| database_failure(Stage::Input, e))?;
    let pending = match &folder {
        Some(folder) => DiscoveryTrackRow::get_pending_by_folder_in(db, &folder.id)
            .await
            .map_err(|e| database_failure(Stage::Input, e))?,
        None => vec![],
    };
    let lifetimes = settings.parse_lifetime_days();
    let seasonal = SeasonalExpiryLookup::load_for_tracks_in(db, &ctx.user_id, &pending).await;
    let mut pending: Vec<_> = (pending.into_iter())
        .map(|t| {
            let expires = expires_at_with_seasonal(&t, &lifetimes, &seasonal);
            (t, expires)
        })
        .collect();
    pending.sort_by_key(|(_, expires)| (expires.is_none(), *expires));
    let run = (effects.current(&ctx.id()).await).and_then(|p| current_progress(&p, Utc::now()));
    let reports = EngineReportRow::latest_per_profile_in(db, &ctx.user_id)
        .await
        .map_err(|e| database_failure(Stage::Input, e))?;
    Ok(Overview {
        settings,
        folder,
        pending,
        run,
        last_run: crate::core::recommend::last_run_of(reports),
    })
}

/// The track's folder when `user_id` owns it: `folder_not_found` for none, and for another
/// user's `discovery_track_not_found`, as for a track that does not exist: no id of another
/// user's tells that it exists.
fn track_folder_of(folder: Option<Folder>, user_id: &str) -> Result<Folder, Failure> {
    let folder = folder.ok_or_else(folder_not_found)?;
    if folder.user_id == user_id {
        Ok(folder)
    } else {
        Err(discovery_track_not_found())
    }
}

/// The track (`discovery_track_not_found` when missing) and its folder (`track_folder_of`).
/// Database errors are `database_failure(stage, e)`.
pub(crate) async fn owned_discovery_track_in(
    db: &SqlitePool,
    track_id: &str,
    user_id: &str,
    stage: Stage,
) -> Result<(DiscoveryTrack, Folder), Failure> {
    let track = DiscoveryTrackRow::get_by_id_in(db, track_id)
        .await
        .map_err(|e| database_failure(stage, e))?
        .ok_or_else(discovery_track_not_found)?;
    let folder = Folder::get_by_id_in(db, &track.folder_id)
        .await
        .map_err(|e| database_failure(stage, e))?;
    let folder = track_folder_of(folder, user_id)?;
    Ok((track, folder))
}

/// `owned_discovery_track_in` for a promote, which then marks the track Promoting:
/// `track_not_pending` when it is not Pending. The owner is checked first, so another user's
/// track is never left promoting.
async fn claim_for_promote_in(
    db: &SqlitePool,
    track_id: &str,
    user_id: &str,
) -> Result<(DiscoveryTrack, Folder), Failure> {
    let owned = owned_discovery_track_in(db, track_id, user_id, Stage::Import).await?;
    if !DiscoveryTrackRow::try_set_promoting_in(db, track_id)
        .await
        .map_err(|e| database_failure(Stage::Import, e))?
    {
        return Err(track_not_pending());
    }
    Ok(owned)
}

/// Why a promote or a removal of a discovery track was not done.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum NotDone {
    /// Refused before the track was claimed: nothing changed.
    Unclaimed(Failure),
    /// Failed after the track was claimed.
    Claimed(Failure),
}

impl NotDone {
    pub(crate) fn into_failure(self) -> Failure {
        match self {
            NotDone::Unclaimed(f) | NotDone::Claimed(f) => f,
        }
    }
}

/// Moves `user`'s pending track `track_id` into its folder's library through `effects.import`
/// with `replace`, claiming it first (D16), and drops its item from its profile folder's library
/// through `queue`. Runs in its own task, so the status and history updates always follow the
/// import even when the caller goes away while the import waits in the library's queue. The
/// track as promoted.
pub(crate) async fn promote(
    db: &SqlitePool,
    effects: &Arc<dyn DiscoveryEffects>,
    queue: &ImportQueue,
    user: &UserId,
    track_id: &str,
    replace: Replace,
) -> Result<DiscoveryTrack, NotDone> {
    promote_to_with_archival(db, effects, queue, user, track_id, None, replace)
        .await
        .map(|(track, _, _)| track)
}

/// Like `promote`, optionally targeting another folder `target_folder_id` owned by `user`
/// instead of the track's discovery folder (for example promoting directly to a shared folder).
/// Returns the promoted track, the folder it was imported into, and whether a background archival
/// FLAC upgrade was enqueued for it. A pick the listener keeps comes through
/// `curation::keep_pick_in`. Resets `Promoting -> Pending` if the detached task panics before
/// completing the promotion.
pub(crate) async fn promote_to_with_archival(
    db: &SqlitePool,
    effects: &Arc<dyn DiscoveryEffects>,
    queue: &ImportQueue,
    user: &UserId,
    track_id: &str,
    target_folder_id: Option<&str>,
    replace: Replace,
) -> Result<(DiscoveryTrack, Folder, bool), NotDone> {
    let revert_db = db.clone();
    let revert_track_id = track_id.to_string();
    let (db, effects, queue, user, track_id, target_folder_id) = (
        db.clone(),
        effects.clone(),
        queue.clone(),
        user.clone(),
        track_id.to_string(),
        target_folder_id.map(str::to_string),
    );
    match tokio::spawn(async move {
        promote_detached(
            &db,
            &*effects,
            &queue,
            &user,
            &track_id,
            target_folder_id.as_deref(),
            replace,
        )
        .await
    })
    .await
    {
        Ok(res) => res,
        Err(e) => {
            if let Err(db_err) = sqlx::query(
                "UPDATE discovery_tracks SET status = 'Pending' \
                 WHERE id = ? AND status = 'Promoting'",
            )
            .bind(&revert_track_id)
            .execute(&revert_db)
            .await
            {
                warn!(
                    "Could not reset track '{}' from Promoting back to Pending after task stop: {}",
                    revert_track_id, db_err
                );
            }
            Err(NotDone::Claimed(promote_stopped(&e)))
        }
    }
}

async fn promote_detached(
    db: &SqlitePool,
    effects: &dyn DiscoveryEffects,
    queue: &ImportQueue,
    user: &UserId,
    track_id: &str,
    target_folder_id: Option<&str>,
    replace: Replace,
) -> Result<(DiscoveryTrack, Folder, bool), NotDone> {
    // Validate an explicit target folder before claiming the track, so an invalid folder leaves
    // the track untouched.
    let explicit_target = match target_folder_id {
        Some(id) => {
            let folder = Folder::get_by_id_in(db, id)
                .await
                .map_err(|e| NotDone::Unclaimed(database_failure(Stage::Import, e)))?
                .filter(|f| f.user_id == user.to_string())
                .ok_or_else(|| NotDone::Unclaimed(folder_not_found()))?;
            Some(folder)
        }
        None => None,
    };
    let (track, source_folder) = (claim_for_promote_in(db, track_id, &user.to_string()).await)
        .map_err(NotDone::Unclaimed)?;
    let target_folder = explicit_target.unwrap_or_else(|| source_folder.clone());
    promote_claimed(
        db,
        effects,
        queue,
        user,
        track,
        source_folder,
        target_folder.clone(),
        replace,
    )
    .await
    .map(|(track, archival_queued)| (track, target_folder, archival_queued))
    .map_err(NotDone::Claimed)
}

/// Derives the staging root directory for `track`: `Discovery/Seasonal/<slug>` when
/// `track.pack_slug` is set, otherwise `Discovery/<profile>`.
pub(crate) fn staging_root(folder: &Folder, track: &DiscoveryTrack) -> PathBuf {
    match track.pack_slug.as_deref().filter(|s| !s.trim().is_empty()) {
        Some(slug) => Path::new(&folder.discovery_path())
            .join("Seasonal")
            .join(slug),
        None => PathBuf::from(folder.discovery_profile_path(&track.profile)),
    }
}

/// The promote of `track`, which claim_for_promote_in claimed. Once the import moved the staged
/// file out of its staging folder, the file's item is dropped from that folder's library
/// (forget_detached); a file the import left there, as beets' copy does, keeps its item.
#[allow(clippy::too_many_arguments)]
async fn promote_claimed(
    db: &SqlitePool,
    effects: &dyn DiscoveryEffects,
    queue: &ImportQueue,
    user: &UserId,
    track: DiscoveryTrack,
    source_folder: Folder,
    target_folder: Folder,
    replace: Replace,
) -> Result<(DiscoveryTrack, bool), Failure> {
    let track_id = track.id.as_str();
    let back_to_pending = || async {
        if let Err(e) =
            DiscoveryTrackRow::update_status_in(db, track_id, &DiscoveryStatus::Pending).await
        {
            warn!("Could not set '{}' back to pending: {e}", track.title);
        }
    };

    let src = PathBuf::from(&track.path);
    // The path beets has the file at: discovery imported it into the canonical staging folder.
    let Ok(staged) = tokio::fs::canonicalize(&src).await else {
        // Pending again, so the expiry handles it.
        back_to_pending().await;
        warn!("Promote of '{}': {} is gone", track.title, track.path);
        return Err(promote_file_gone());
    };

    let target = PathBuf::from(&target_folder.path);
    let imported = match effects.import(&src, &target, user, replace).await {
        Ok(imported) => imported,
        Err(failure) => {
            back_to_pending().await;
            return Err(failure);
        }
    };

    let profile_root = staging_root(&source_folder, &track);
    if let Some(parent) = src.parent() {
        let _ = crate::server_fns::cleanup_empty_ancestors(parent, &profile_root).await;
    }
    if matches!(tokio::fs::try_exists(&staged).await, Ok(false)) {
        forget_detached(queue, staged, profile_root);
    }

    DiscoveryTrackRow::update_status_with_path_in(
        db,
        track_id,
        &DiscoveryStatus::Promoted,
        imported.as_deref(),
    )
    .await
    .map_err(|e| database_failure(Stage::Import, e))?;

    if let Some(song_id) = track.song_id.as_deref().filter(|s| !s.trim().is_empty()) {
        if let Err(e) =
            DiscoveryTrackRow::prune_discovery_rating_origin_in(db, &track.folder_id, song_id).await
        {
            warn!(
                "Could not prune discovery rating origin for promoted track '{}': {e}",
                track.title
            );
        }
        crate::navidrome_proxy::invalidate_transcode_song(song_id);
    }

    let archival_upgrade_queued = match crate::core::archival::maybe_enqueue_for_promoted_discovery_in(
        db,
        &source_folder.user_id,
        &target_folder.id,
        &track,
    )
    .await
    {
        Ok(shared::download::ArchivalUpgradeOutcome::Enqueued { .. }) => true,
        Ok(_) => false,
        Err(f) => {
            warn!(
                "Failed to evaluate archival FLAC upgrade for promoted track '{}': {}",
                track.title,
                crate::core::logged(&f)
            );
            false
        }
    };

    if let Err(e) = DiscoveryHistoryRow::update_outcome_in(
        db,
        &source_folder.user_id,
        &track.artist,
        &track.title,
        &DiscoveryHistoryRow::profile_for(&track),
        "promoted",
    )
    .await
    {
        warn!(
            "Failed to update history for promoted track '{}': {}",
            track.title, e
        );
    }

    info!(
        "Promoted discovery track: {} -> {}",
        track.title, target_folder.path
    );
    if track.pack_slug.is_some() {
        effects.scan_kept_seasonal(user);
    } else {
        crate::core::scan::spawn_quick_scan(user.clone());
    }
    if let Some(song_id) = track.song_id.as_deref().filter(|s| !s.trim().is_empty()) {
        crate::core::catalog::clear_recently_deleted_songs(user.as_str(), &[song_id.to_string()]);
        crate::core::sonic::SONIC.enqueue_song_ids(vec![song_id.to_string()]);
    }
    crate::events::notify_user(
        user,
        &[
            shared::events::StateDomain::Discovery,
            shared::events::StateDomain::Library,
            shared::events::StateDomain::Mixes,
        ],
        None,
        Some(track.id.clone()),
    );
    Ok((
        DiscoveryTrack {
            status: DiscoveryStatus::Promoted,
            ..track
        },
        archival_upgrade_queued,
    ))
}

/// Deletes `user`'s pending track `track_id` from its profile folder and marks it removed,
/// claiming it first (claim_removal_in, D16). The track as removed.
#[cfg(test)]
pub(crate) async fn remove_in(
    db: &SqlitePool,
    queue: &ImportQueue,
    user: &UserId,
    track_id: &str,
) -> Result<DiscoveryTrack, NotDone> {
    remove_in_with_mbid(db, queue, user, track_id, None).await
}

/// Like `remove_in`, storing `recording_mbid` on `discovery_rejections` when available.
pub(crate) async fn remove_in_with_mbid(
    db: &SqlitePool,
    queue: &ImportQueue,
    user: &UserId,
    track_id: &str,
    recording_mbid: Option<&str>,
) -> Result<DiscoveryTrack, NotDone> {
    let (track, folder) =
        (owned_discovery_track_in(db, track_id, &user.to_string(), Stage::Delete).await)
            .map_err(NotDone::Unclaimed)?;
    claim_removal_in(db, &track)
        .await
        .map_err(NotDone::Unclaimed)?;
    (remove_claimed_with_mbid_in(db, queue, &track, &folder, StagedOutcome::Removed, recording_mbid)
        .await)
        .map_err(NotDone::Claimed)?;
    let patch_song_id = track
        .song_id
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string);
    let patch = patch_song_id
        .as_ref()
        .map(|sid| shared::events::CurationPatch {
            song_id: sid.clone(),
            starred: None,
            rating: None,
            dropped: Some(true),
            kept: None,
        });
    let resource_id = patch_song_id.or_else(|| Some(track.id.clone()));
    crate::events::notify_user(
        user,
        &[
            shared::events::StateDomain::Curation,
            shared::events::StateDomain::Library,
            shared::events::StateDomain::Discovery,
            shared::events::StateDomain::Mixes,
        ],
        patch,
        resource_id,
    );
    Ok(DiscoveryTrack {
        status: DiscoveryStatus::Removed,
        ..track
    })
}

/// Maximum number of unique non-empty song IDs accepted per `/api/discovery/statuses` call.
pub(crate) const MAX_DISCOVERY_STATUS_IDS: usize = 500;

/// Returns the authoritative latest discovery status (lowercased) per `song_id` for `user_id`,
/// capped to [`MAX_DISCOVERY_STATUS_IDS`] unique non-empty IDs.
///
/// Ordering matches `endless::classify_discovery_rows`: newest `created_at` wins, with ties broken
/// in favor of active statuses (`promoted` > `promoting` > `pending` > non-active) and then `id DESC`.
/// Song IDs with no `discovery_tracks` row owned by `user_id` are omitted.
pub(crate) async fn get_discovery_statuses_in(
    db: &SqlitePool,
    user_id: &str,
    song_ids: &[String],
) -> Result<HashMap<String, String>, String> {
    let mut seen = HashSet::new();
    let unique: Vec<&str> = song_ids
        .iter()
        .map(|s| s.trim())
        .filter(|s| !s.is_empty() && seen.insert(*s))
        .take(MAX_DISCOVERY_STATUS_IDS)
        .collect();
    if unique.is_empty() {
        return Ok(HashMap::new());
    }

    let mut qb = sqlx::QueryBuilder::new(
        "SELECT t.song_id, t.status \
         FROM discovery_tracks t \
         JOIN folders f ON f.id = t.folder_id \
         WHERE f.user_id = ",
    );
    qb.push_bind(user_id);
    qb.push(" AND t.song_id IN (");
    let mut separated = qb.separated(", ");
    for sid in &unique {
        separated.push_bind(*sid);
    }
    separated.push_unseparated(
        ") ORDER BY t.created_at DESC, \
         CASE LOWER(TRIM(t.status)) \
             WHEN 'promoted' THEN 3 \
             WHEN 'promoting' THEN 2 \
             WHEN 'pending' THEN 1 \
             ELSE 0 \
         END DESC, \
         t.id DESC",
    );

    let rows: Vec<(String, String)> = qb
        .build_query_as()
        .fetch_all(db)
        .await
        .map_err(|e| e.to_string())?;

    let mut statuses = HashMap::new();
    for (song_id, status) in rows {
        let sid = song_id.trim();
        let norm = status.trim().to_ascii_lowercase();
        if !sid.is_empty() && !norm.is_empty() {
            statuses.entry(sid.to_string()).or_insert(norm);
        }
    }
    Ok(statuses)
}

/// Where `folder`'s Discovery folder is in Navidrome (place_in over the known roots). When no
/// known root holds it, the folder's pending tracks teach one as Navidrome lists them, the way
/// an import's index wait learns a root (index::listed), until a root holds the folder. None
/// when none does: Navidrome's paths of the folder's songs are then unknown.
pub(crate) async fn discovery_place_in(
    db: &SqlitePool,
    navi: &NavidromeClient,
    music_path: Option<&Path>,
    folder: &Folder,
) -> Result<Option<NavidromePlace>, Failure> {
    let discovery = PathBuf::from(folder.discovery_path());
    if let Some(place) = place_in(&discovery, &known_roots_in(db, music_path).await?) {
        return Ok(Some(place));
    }
    let library = Path::new(&folder.path);
    let tracks = DiscoveryTrackRow::get_pending_by_folder_in(db, &folder.id)
        .await
        .map_err(|e| database_failure(Stage::Playlist, e))?;
    for track in tracks {
        let local = PathBuf::from(&track.path);
        let Ok(path) = local.strip_prefix(library) else {
            continue;
        };
        let item = ImportedItem {
            path: path.to_path_buf(),
            recording_mbid: None,
            artist: track.artist,
            title: track.title,
            album: track.album,
            beets_id: None,
            release_mbid: None,
            match_per_mille: None,
        };
        let found = library_songs(navi, library, &item)
            .await
            .map_err(|e| navidrome_failure(Stage::Playlist, &e))?;
        if found.iter().any(|song| song.library_path.is_empty()) {
            if let Some(root) = paths::playlist_root(&found, &local).await {
                if let Some(place) = place_in(&discovery, &[root]) {
                    return Ok(Some(place));
                }
            }
            continue;
        }
        match paths::learn_in(db, &found, &local).await {
            Ok(learned) if learned.is_empty() => continue,
            Ok(_) => {}
            Err(e) => {
                warn!(
                    "Could not learn where Navidrome's libraries are on this machine from {}: {e}",
                    local.display()
                );
                continue;
            }
        }
        if let Some(place) = place_in(&discovery, &known_roots_in(db, music_path).await?) {
            return Ok(Some(place));
        }
    }
    Ok(None)
}

#[cfg(test)]
pub(crate) mod test_support {
    use std::collections::HashMap;
    use std::path::{Path, PathBuf};
    use std::sync::{Arc, Mutex};

    use async_trait::async_trait;
    use shared::failure::Failure;
    use shared::navidrome::{DiscoveryProgress, DiscoveryTrack};
    use sqlx::SqlitePool;
    use tokio::sync::Notify;

    use super::{claim_run, seasonal_pack_size_in, DiscoveryEffects, Replace};
    use crate::auth::UserId;
    use crate::models::contextual::ContextualMixStateRow;
    use crate::models::user_settings::{UpdateUserSettings, UserSettings};
    use crate::test_navidrome::{native_playlist, NavidromeStub, DISCOVERY_RULES};

    /// alice kept `file` from her seasonal mix "polka", whose playlist in `navi` is "pl".
    /// Navidrome knows the file by another id than the staged one.
    pub(crate) async fn keep_from_polka(
        db: &SqlitePool,
        navi: &NavidromeStub,
        folder_id: &str,
        file: &Path,
    ) {
        let update = UpdateUserSettings {
            discovery_enabled: Some(true),
            ..Default::default()
        };
        UserSettings::upsert_in(db, "alice", update).await.unwrap();
        let mix = serde_json::json!({
            "slug": "polka", "kind": "seasonal", "custom_name": "Polka", "theme_tags": ["polka"],
        });
        let mix = serde_json::from_value(mix).unwrap();
        crate::core::contextual::upsert_mix_definition_in(db, &crate::core::test_ctx("alice"), mix)
            .await
            .unwrap();
        ContextualMixStateRow::upsert_playlist_id_in(db, "alice", "polka", Some("pl"), None)
            .await
            .unwrap();
        // A new mix never inherits an earlier mix's kept songs. Create it before the Keep.
        sqlx::query(
            "INSERT INTO discovery_tracks
             (id, song_id, title, artist, album, path, folder_id, profile, status, pack_slug,
              promoted_path)
             VALUES ('polka-pick', 'polka-staged', 'Tune', 'Act', 'Album', '/staged', ?,
                     'Seasonal:polka', 'Promoted', 'polka', ?)",
        )
        .bind(folder_id)
        .bind(file.to_str().unwrap())
        .execute(db)
        .await
        .unwrap();
        let playlist = native_playlist("pl", "Polka", 1, false, Some(DISCOVERY_RULES));
        navi.answer("/api/playlist/pl", &[&playlist]);
    }

    /// The mix "polka" still counts the kept song, and its playlist asks for it at `path`.
    pub(crate) async fn assert_polka_has(
        db: &SqlitePool,
        navi: &NavidromeStub,
        folder_id: &str,
        path: &str,
    ) {
        let now = chrono::Utc::now();
        let size = seasonal_pack_size_in(db, "alice", folder_id, "polka", now).await.unwrap();
        assert_eq!(size, 1, "no other song is needed in its place");
        let sent = navi.posted("/api/playlist/pl");
        let sent: serde_json::Value =
            serde_json::from_str(sent.last().expect("the playlist was updated")).unwrap();
        assert_eq!(
            sent["rules"],
            soulbeet::navidrome::filepath_rules_with_songs(
                1,
                "alice/Discovery/Seasonal/polka/",
                &[(1, path.to_string())],
            )
        );
    }

    /// Runs kept in a map under claim_run, generations and imports recorded, imports answering
    /// Ok unless `fail_imports` gave a failure, held when `hold_imports` asked for it.
    #[derive(Default)]
    pub(crate) struct TestDiscovery {
        runs: Mutex<HashMap<String, DiscoveryProgress>>,
        generated: Mutex<Vec<String>>,
        imports: Mutex<Vec<(PathBuf, PathBuf, Replace)>>,
        seasonal_scans: Mutex<Vec<String>>,
        refills: Mutex<Vec<Option<String>>>,
        hold: Mutex<Option<(Arc<Notify>, Arc<Notify>)>>,
        import_failure: Mutex<Option<Failure>>,
    }

    impl TestDiscovery {
        /// The users a generation was started for, in order.
        pub(crate) fn generated(&self) -> Vec<String> {
            self.generated.lock().unwrap().clone()
        }

        /// Each import's source, target and rule, in order.
        pub(crate) fn imports(&self) -> Vec<(PathBuf, PathBuf, Replace)> {
            self.imports.lock().unwrap().clone()
        }

        /// The users a kept seasonal song was scanned for, in order.
        pub(crate) fn seasonal_scans(&self) -> Vec<String> {
            self.seasonal_scans.lock().unwrap().clone()
        }

        /// The seasonal mix, if any, of each track a refill was asked for, in order.
        pub(crate) fn refills(&self) -> Vec<Option<String>> {
            self.refills.lock().unwrap().clone()
        }

        /// From now on an import notifies the first when it is reached, then waits for the
        /// second.
        pub(crate) fn hold_imports(&self) -> (Arc<Notify>, Arc<Notify>) {
            let pair = (Arc::new(Notify::new()), Arc::new(Notify::new()));
            *self.hold.lock().unwrap() = Some(pair.clone());
            pair
        }

        /// From now on every import answers `failure`.
        pub(crate) fn fail_imports(&self, failure: Failure) {
            *self.import_failure.lock().unwrap() = Some(failure);
        }
    }

    #[async_trait]
    impl DiscoveryEffects for TestDiscovery {
        async fn claim(&self, user: &UserId, progress: DiscoveryProgress) -> Result<(), Failure> {
            claim_run(&mut self.runs.lock().unwrap(), &user.to_string(), progress)
        }

        async fn current(&self, user: &UserId) -> Option<DiscoveryProgress> {
            self.runs.lock().unwrap().get(&user.to_string()).cloned()
        }

        fn generate(&self, user: &UserId) {
            self.generated.lock().unwrap().push(user.to_string());
        }

        fn scan_kept_seasonal(&self, user: &UserId) {
            self.seasonal_scans.lock().unwrap().push(user.to_string());
        }

        fn refill_season(&self, _user: &UserId, removed: &DiscoveryTrack) {
            self.refills.lock().unwrap().push(removed.pack_slug.clone());
        }

        async fn import(
            &self,
            src: &Path,
            target: &Path,
            _actor: &UserId,
            replace: Replace,
        ) -> Result<Option<PathBuf>, Failure> {
            let entry = (src.to_path_buf(), target.to_path_buf(), replace);
            self.imports.lock().unwrap().push(entry);
            let hold = self.hold.lock().unwrap().clone();
            if let Some((reached, release)) = hold {
                reached.notify_one();
                release.notified().await;
            }
            match self.import_failure.lock().unwrap().clone() {
                Some(failure) => Err(failure),
                None => Ok(Some(target.join("imported.flac"))),
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::test_support::TestDiscovery;
    use super::*;
    use crate::core::delete_guard::test_support::Library;
    use crate::core::test_ctx;
    use crate::import_queue::test_support::stub_queue;
    use crate::models::contextual::ContextualMixStateRow;
    use crate::models::user_settings::{UpdateUserSettings, UserSettings};
    use crate::test_navidrome::NavidromeStub;

    #[test]
    fn a_track_expires_its_profiles_lifetime_after_it_was_made() {
        let track = |created_at: &str, profile: &str| DiscoveryTrack {
            id: "t1".into(),
            song_id: None,
            title: "O Holy Night".into(),
            artist: "Marrow Choir".into(),
            album: "Winter Songs".into(),
            path: "/music/alice/Discovery/Balanced/03.flac".into(),
            folder_id: "alice-music".into(),
            profile: profile.into(),
            rating: None,
            status: DiscoveryStatus::Pending,
            created_at: created_at.into(),
            exclude_from_core_taste: false,
            reason: None,
            culture_bucket: None,
            pack_slug: None,
        };
        let lifetimes = HashMap::from([("Balanced".to_string(), 14u32)]);
        let expires_at = |track: &DiscoveryTrack| {
            expires_at_with_seasonal(track, &lifetimes, &SeasonalExpiryLookup::default())
        };
        assert_eq!(
            expires_at(&track("2026-11-15 20:00:00", "Balanced")).map(|t| t.to_rfc3339()),
            Some("2026-11-29T20:00:00+00:00".into())
        );
        assert_eq!(
            expires_at(&track("2026-11-15T20:00:00+01:00", "Explore")).map(|t| t.to_rfc3339()),
            Some("2026-11-22T19:00:00+00:00".into())
        );
        assert_eq!(expires_at(&track("yesterday", "Balanced")), None);
        let legacy = UserSettings::lifetime_days(r#"{"Balanced":4294967295}"#);
        assert_eq!(
            expires_at_with_seasonal(
                &track("2026-11-15 20:00:00", "Balanced"),
                &legacy,
                &SeasonalExpiryLookup::default(),
            ),
            None
        );
    }

    #[test]
    fn a_finished_run_is_shown_until_its_sixth_minute() {
        let done = DiscoveryProgress {
            status: GenerationStatus::Complete,
            completed_at: Some("2026-11-15T20:00:00+00:00".into()),
            ..Default::default()
        };
        let at = |s: &str| s.parse::<DateTime<Utc>>().unwrap();
        assert!(current_progress(&done, at("2026-11-15T20:05:59Z")).is_some());
        assert!(current_progress(&done, at("2026-11-15T20:06:00Z")).is_none());
        let running = DiscoveryProgress {
            status: GenerationStatus::Running,
            ..Default::default()
        };
        assert!(current_progress(&running, at("2026-11-16T20:00:00Z")).is_some());
    }

    #[tokio::test]
    async fn another_users_track_is_refused_before_it_is_claimed() {
        let db = crate::db::test_db::migrated().await;
        let folder = crate::core::folder_of(&db, "alice").await;
        sqlx::query(
            "INSERT INTO discovery_tracks (id, title, artist, album, path, folder_id)
             VALUES ('t1', 'Wake Up', 'Kowloon', 'Come Over', '/music/alice/x.flac', ?)",
        )
        .bind(&folder)
        .execute(&db)
        .await
        .unwrap();
        let claim = |user: &'static str| {
            let db = db.clone();
            async move {
                claim_for_promote_in(&db, "t1", user)
                    .await
                    .map(|(track, folder)| (track.id, folder.user_id))
            }
        };

        assert_eq!(claim("bob").await, Err(discovery_track_not_found()));
        // Still Pending, so its owner can promote it.
        assert_eq!(
            claim("alice").await,
            Ok(("t1".to_string(), "alice".to_string()))
        );
        assert_eq!(claim("alice").await, Err(track_not_pending()));
    }

    #[test]
    fn promote_refusals_keep_their_text() {
        use FailureCode::*;
        use RetryAdvice::*;
        for (f, code, stage, retry, message) in [
            (
                discovery_track_not_found(),
                UnknownHandle,
                Stage::Input,
                NotRetryable,
                "Discovery track not found",
            ),
            (
                track_not_pending(),
                ExpiredHandle,
                Stage::Input,
                NotRetryable,
                "Track is no longer pending (already promoted, removed, or being promoted)",
            ),
            (
                promote_file_gone(),
                ImportFilesGone,
                Stage::Import,
                NotRetryable,
                "The downloaded file is gone",
            ),
        ] {
            assert_eq!(
                (f.code, f.stage, f.retry, f.message.as_str()),
                (code, stage, retry, message)
            );
        }
    }

    #[test]
    fn only_the_folder_owner_may_change_a_discovery_track() {
        let folder = |user_id: &str| Folder {
            id: "f1".into(),
            user_id: user_id.into(),
            name: "Music".into(),
            path: "/music".into(),
        };
        assert_eq!(
            track_folder_of(Some(folder("user-b")), "user-a"),
            Err(discovery_track_not_found())
        );
        assert_eq!(track_folder_of(None, "user-a"), Err(folder_not_found()));
        assert_eq!(
            track_folder_of(Some(folder("user-a")), "user-a"),
            Ok(folder("user-a"))
        );
    }

    #[tokio::test]
    async fn a_promote_that_panics_is_an_import_that_stopped() {
        let e = tokio::spawn(async { panic!("boom") }).await.unwrap_err();
        let f = promote_stopped(&e);
        assert_eq!(
            (f.code, f.retry),
            (FailureCode::ImportBeetsFailed, RetryAdvice::SameSourceLater)
        );
        assert_eq!(f.message, format!("Promote stopped: {e}"));
    }

    #[test]
    fn a_second_start_is_refused_while_the_first_runs() {
        let running = || DiscoveryProgress {
            status: GenerationStatus::Running,
            ..Default::default()
        };
        let mut runs = HashMap::new();
        assert_eq!(claim_run(&mut runs, "user-a", running()), Ok(()));
        assert_eq!(
            claim_run(&mut runs, "user-a", running()),
            Err(generation_running())
        );
        assert_eq!(claim_run(&mut runs, "user-b", running()), Ok(()));
        runs.get_mut("user-a").unwrap().status = GenerationStatus::Complete;
        assert_eq!(claim_run(&mut runs, "user-a", running()), Ok(()));
    }

    #[tokio::test]
    async fn a_run_starts_only_when_discovery_is_on_with_a_folder_and_once_at_a_time() {
        let lib = Library::new().await;
        let (effects, ctx) = (TestDiscovery::default(), test_ctx("alice"));
        UserSettings::upsert_in(
            &lib.db,
            "alice",
            UpdateUserSettings {
                discovery_enabled: Some(false),
                ..Default::default()
            },
        )
        .await
        .unwrap();
        assert_eq!(
            start_in(&lib.db, &effects, &ctx).await.unwrap_err().message,
            "Discovery is not enabled"
        );
        UserSettings::upsert_in(
            &lib.db,
            "alice",
            UpdateUserSettings {
                discovery_enabled: Some(true),
                ..Default::default()
            },
        )
        .await
        .unwrap();
        // Without a personal library folder, discovery cannot start.
        sqlx::query("DELETE FROM folders WHERE user_id = 'alice'")
            .execute(&lib.db)
            .await
            .unwrap();
        assert_eq!(
            start_in(&lib.db, &effects, &ctx).await,
            Err(discovery_folder_required())
        );
        assert!(effects.generated().is_empty());
        // Once the user has their personal library folder, discovery starts cleanly.
        lib.folder("alice", "alice-music", "music/alice", false).await;
        let progress = start_in(&lib.db, &effects, &ctx).await.unwrap();
        assert_eq!(
            progress
                .profiles
                .iter()
                .map(|p| (p.profile.as_str(), p.phase))
                .collect::<Vec<_>>(),
            vec![
                ("Conservative", ProfilePhase::Waiting),
                ("Balanced", ProfilePhase::Waiting),
                ("Adventurous", ProfilePhase::Waiting)
            ]
        );
        assert_eq!(effects.generated(), vec!["alice".to_string()]);
        assert_eq!(
            start_in(&lib.db, &effects, &ctx).await.unwrap_err().message,
            "Discovery generation already in progress"
        );
    }

    /// The native `GET /api/song` answer of one song of library 1 (at /navidrome/music, which
    /// is no folder here) at `path`, 5 bytes, modified at mtime() as the test files are.
    fn listed_song(path: &str) -> String {
        format!(
            r#"[{{"id":"f2c4d1a8b0e94c37a6d5e8b1c2a3f405","libraryId":1,"libraryPath":"/navidrome/music","path":"{path}",
        "title":"t1","album":"Winter Songs","artist":"Marrow Choir","albumArtist":"Marrow Choir","size":5,"suffix":"flac","missing":false,
        "updatedAt":"2026-11-15T10:01:30.123456789Z"}}]"#
        )
    }

    async fn folder(lib: &Library, id: &str) -> Folder {
        Folder::get_by_id_in(&lib.db, id).await.unwrap().unwrap()
    }

    #[tokio::test]
    async fn each_users_discovery_folder_is_placed_in_the_library_a_listed_track_teaches() {
        let lib = Library::new().await;
        lib.write("alice/Discovery/Balanced/Marrow Choir/03.flac", b"audio");
        let staged = lib
            .root
            .join("music/alice/Discovery/Balanced/Marrow Choir/03.flac");
        lib.pending_track("t1", "alice-music", "Balanced", &staged, None)
            .await;
        let navi = NavidromeStub::start();
        navi.answer(
            "/api/song",
            &[&listed_song(
                "alice/Discovery/Balanced/Marrow Choir/03.flac",
            )],
        );
        let alice = folder(&lib, "alice-music").await;
        let alice = discovery_place_in(&lib.db, &navi.client(), None, &alice)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(
            alice,
            NavidromePlace {
                library_id: 1,
                path: "alice/Discovery".into()
            }
        );
        assert_eq!(
            alice.child("Balanced").song_prefix(),
            "alice/Discovery/Balanced/"
        );
        let asked = navi.asked().len();

        // bob's folder is in the root alice's track taught, so Navidrome is not asked again.
        let bob = folder(&lib, "bob-music").await;
        let bob = discovery_place_in(&lib.db, &navi.client(), None, &bob)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(
            bob.child("Balanced").song_prefix(),
            "bob/Discovery/Balanced/"
        );
        assert_eq!(navi.asked().len(), asked);
    }

    #[tokio::test]
    async fn a_hidden_root_places_a_seasonal_playlist_without_saving_a_mapping() {
        let lib = Library::new().await;
        let rel = "alice/Discovery/Seasonal/winter/03.flac";
        lib.write(rel, b"audio");
        let staged = lib.root.join("music").join(rel);
        lib.pending_track("t1", "alice-music", "Seasonal:winter", &staged, None)
            .await;
        let navi = NavidromeStub::start();
        let hidden = listed_song(rel).replace(r#""libraryPath":"/navidrome/music","#, "");
        navi.answer("/api/song", &[&hidden]);
        let alice = folder(&lib, "alice-music").await;
        let place = discovery_place_in(&lib.db, &navi.client(), None, &alice)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(place.library_id, 1);
        assert_eq!(place.path, "alice/Discovery");
        assert!(known_roots_in(&lib.db, None).await.unwrap().is_empty());
        assert_eq!(navi.asked(), ["/auth/login", "/api/song"]);
    }

    #[tokio::test]
    async fn a_discovery_folder_navidrome_lists_no_track_of_has_no_place() {
        let lib = Library::new().await;
        lib.write("alice/Discovery/Balanced/Marrow Choir/03.flac", b"audio");
        let staged = lib
            .root
            .join("music/alice/Discovery/Balanced/Marrow Choir/03.flac");
        lib.pending_track("t1", "alice-music", "Balanced", &staged, None)
            .await;
        let navi = NavidromeStub::start();
        navi.answer("/api/song", &["[]"]);
        let alice = folder(&lib, "alice-music").await;
        assert_eq!(
            discovery_place_in(&lib.db, &navi.client(), None, &alice)
                .await
                .unwrap(),
            None
        );
        // NAVIDROME_MUSIC_PATH places it without asking Navidrome.
        let asked = navi.asked().len();
        let music = lib.root.join("music");
        assert_eq!(
            discovery_place_in(&lib.db, &navi.client(), Some(music.as_path()), &alice)
                .await
                .unwrap(),
            Some(NavidromePlace {
                library_id: 1,
                path: "alice/Discovery".into()
            })
        );
        assert_eq!(navi.asked().len(), asked);
    }

    fn staged_file(lib: &Library) -> PathBuf {
        let staged = lib.root.join("music/alice/Discovery/Explore/03.flac");
        std::fs::create_dir_all(staged.parent().unwrap()).unwrap();
        std::fs::write(&staged, b"audio").unwrap();
        staged
    }

    #[tokio::test]
    async fn another_users_track_is_neither_promoted_nor_removed() {
        let lib = Library::new().await;
        let staged = staged_file(&lib);
        lib.pending_track("t1", "alice-music", "Explore", &staged, None)
            .await;
        let effects: Arc<dyn DiscoveryEffects> = Arc::new(TestDiscovery::default());
        let (queue, stub) = stub_queue();
        let bob = UserId::new("bob");
        let ui = Replace::Guarded(Origin::Ui);
        assert_eq!(
            promote(&lib.db, &effects, &queue, &bob, "t1", ui)
                .await
                .unwrap_err(),
            NotDone::Unclaimed(discovery_track_not_found())
        );
        assert_eq!(
            remove_in(&lib.db, &queue, &bob, "t1").await.unwrap_err(),
            NotDone::Unclaimed(discovery_track_not_found())
        );
        assert!(staged.exists());
        assert_eq!(lib.track_status("t1").await, "Pending");
        assert!(stub.forgets().is_empty());
        let profile = std::fs::canonicalize(staged.parent().unwrap()).unwrap();
        let canonical = std::fs::canonicalize(&staged).unwrap();
        assert_eq!(
            remove_in(&lib.db, &queue, &lib.alice(), "t1")
                .await
                .unwrap()
                .id,
            "t1"
        );
        assert!(!staged.exists());
        assert_eq!(stub.forgets_once(1).await, vec![(profile, canonical)]);
    }

    #[tokio::test]
    async fn two_promotes_of_one_track_claim_it_once() {
        let lib = Library::new().await;
        let staged = staged_file(&lib);
        lib.pending_track("t1", "alice-music", "Explore", &staged, None)
            .await;
        let test = Arc::new(TestDiscovery::default());
        let (reached, release) = test.hold_imports();
        let effects: Arc<dyn DiscoveryEffects> = test.clone();
        let (queue, stub) = stub_queue();
        let ui = Replace::Guarded(Origin::Ui);
        let first = tokio::spawn({
            let (db, effects, alice) = (lib.db.clone(), effects.clone(), lib.alice());
            let (queue, ui) = (queue.clone(), ui.clone());
            async move { promote(&db, &effects, &queue, &alice, "t1", ui).await }
        });
        // The first holds the claim and waits in its import.
        reached.notified().await;
        assert_eq!(
            promote(&lib.db, &effects, &queue, &lib.alice(), "t1", ui)
                .await
                .unwrap_err(),
            NotDone::Unclaimed(track_not_pending())
        );
        assert_eq!(
            remove_in(&lib.db, &queue, &lib.alice(), "t1")
                .await
                .unwrap_err(),
            NotDone::Unclaimed(track_not_pending())
        );
        assert!(staged.exists());
        release.notify_one();
        assert_eq!(first.await.unwrap().unwrap().id, "t1");
        assert_eq!(
            (lib.track_status("t1").await, test.imports().len()),
            ("Promoted".into(), 1)
        );
        // The import left the staged file where it was, as beets' copy does, so its item stays.
        assert!(staged.exists() && stub.forgets().is_empty());
    }

    #[tokio::test]
    async fn a_promote_that_moved_the_staged_file_drops_its_item_from_the_profiles_library() {
        let lib = Library::new().await;
        let staged = staged_file(&lib);
        lib.pending_track("t1", "alice-music", "Explore", &staged, None)
            .await;
        let profile = std::fs::canonicalize(staged.parent().unwrap()).unwrap();
        let canonical = std::fs::canonicalize(&staged).unwrap();
        let test = Arc::new(TestDiscovery::default());
        let (reached, release) = test.hold_imports();
        let effects: Arc<dyn DiscoveryEffects> = test.clone();
        let (queue, stub) = stub_queue();
        let promoting = tokio::spawn({
            let (db, alice) = (lib.db.clone(), lib.alice());
            let (effects, queue) = (effects.clone(), queue.clone());
            let ui = Replace::Guarded(Origin::Ui);
            async move { promote(&db, &effects, &queue, &alice, "t1", ui).await }
        });
        // beets moves the file into the library, as `move: yes` does.
        reached.notified().await;
        std::fs::remove_file(&staged).unwrap();
        release.notify_one();
        assert_eq!(promoting.await.unwrap().unwrap().id, "t1");
        assert_eq!(lib.track_status("t1").await, "Promoted");
        let destination: String =
            sqlx::query_scalar("SELECT promoted_path FROM discovery_tracks WHERE id = 't1'")
                .fetch_one(&lib.db)
                .await
                .unwrap();
        assert_eq!(
            Path::new(&destination),
            lib.root.join("music/alice/imported.flac")
        );
        assert_eq!(stub.forgets_once(1).await, vec![(profile, canonical)]);
    }

    #[tokio::test]
    async fn only_a_kept_seasonal_song_updates_its_playlist_before_the_scan() {
        let lib = Library::new().await;
        let test = Arc::new(TestDiscovery::default());
        let effects: Arc<dyn DiscoveryEffects> = test.clone();
        let (queue, _stub) = stub_queue();
        let staged = staged_file(&lib);
        for (id, slug) in [("rolling", None), ("seasonal", Some("winter_holiday"))] {
            lib.pending_track(id, "alice-music", "Explore", &staged, None).await;
            sqlx::query("UPDATE discovery_tracks SET pack_slug = ? WHERE id = ?")
                .bind(slug)
                .bind(id)
                .execute(&lib.db)
                .await
                .unwrap();
            let ui = Replace::Guarded(Origin::Ui);
            promote(&lib.db, &effects, &queue, &lib.alice(), id, ui).await.unwrap();
            let expected = slug.map(|_| "alice".to_string());
            assert_eq!(test.seasonal_scans(), Vec::from_iter(expected), "{id}");
        }
    }

    #[tokio::test]
    async fn only_a_pending_track_is_removed() {
        let lib = Library::new().await;
        let staged = staged_file(&lib);
        lib.pending_track("t1", "alice-music", "Explore", &staged, None)
            .await;
        let (queue, stub) = stub_queue();
        for status in ["Promoting", "Promoted", "Removing", "Removed"] {
            sqlx::query("UPDATE discovery_tracks SET status = ? WHERE id = 't1'")
                .bind(status)
                .execute(&lib.db)
                .await
                .unwrap();
            assert_eq!(
                remove_in(&lib.db, &queue, &lib.alice(), "t1")
                    .await
                    .unwrap_err(),
                NotDone::Unclaimed(track_not_pending()),
                "{status}"
            );
            assert_eq!(lib.track_status("t1").await, status);
            assert!(staged.exists());
            assert_ne!(lib.history_outcome("t1").await, "removed");
        }
        assert!(stub.forgets().is_empty());
    }

    #[tokio::test]
    async fn only_a_track_the_sync_found_expirable_expires_and_only_past_its_lifetime() {
        let lib = Library::new().await;
        let mut staged = vec![];
        for (id, name) in [("t1", "03.flac"), ("t2", "04.flac")] {
            let path = lib.root.join("music/alice/Discovery/Explore").join(name);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(&path, b"audio").unwrap();
            lib.pending_track(id, "alice-music", "Explore", &path, None)
                .await;
            staged.push(path);
        }
        let folder = Folder::get_by_id_in(&lib.db, "alice-music")
            .await
            .unwrap()
            .unwrap();
        // t2 is one the sync found rated to keep, or could not tell.
        let expirable = HashSet::from(["t1".to_string()]);
        let (queue, stub) = stub_queue();
        let profile = std::fs::canonicalize(staged[0].parent().unwrap()).unwrap();
        let canonical = std::fs::canonicalize(&staged[0]).unwrap();
        let lifetimes = HashMap::new();
        assert_eq!(
            expire_in(&lib.db, &queue, &folder, &lifetimes, Utc::now(), &expirable).await,
            Ok(0)
        );
        assert!(staged[0].exists());
        let later = Utc::now() + Duration::days(8);
        assert_eq!(
            expire_in(&lib.db, &queue, &folder, &lifetimes, later, &expirable).await,
            Ok(1)
        );
        assert_eq!(
            (
                lib.track_status("t1").await,
                lib.history_outcome("t1").await
            ),
            ("Removed".into(), "expired".into())
        );
        assert!(!staged[0].exists());
        assert_eq!(lib.track_status("t2").await, "Pending");
        assert!(staged[1].exists());
        assert_eq!(stub.forgets_once(1).await, vec![(profile, canonical)]);
    }

    #[tokio::test]
    async fn a_promote_nobody_could_look_up_leaves_the_song_where_it_can_be_added_later() {
        let lib = Library::new().await;
        let staged = staged_file(&lib);
        lib.pending_track("t1", "alice-music", "Explore", &staged, None)
            .await;
        let refused = Failure::new(
            FailureCode::ImportLookupFailed,
            Stage::Import,
            RetryAdvice::SameSourceLater,
            "Lookup failed in MusicBrainz: too many 503 error responses",
        );
        let test = TestDiscovery::default();
        test.fail_imports(refused.clone());
        let failing: Arc<dyn DiscoveryEffects> = Arc::new(test);
        let answers: Arc<dyn DiscoveryEffects> = Arc::new(TestDiscovery::default());
        let (queue, stub) = stub_queue();
        let add = |effects| {
            let ui = Replace::Guarded(Origin::Ui);
            let (db, queue, alice) = (&lib.db, &queue, lib.alice());
            async move { promote(db, effects, queue, &alice, "t1", ui).await }
        };
        assert_eq!(add(&failing).await.unwrap_err(), NotDone::Claimed(refused));
        assert_eq!(lib.track_status("t1").await, "Pending");
        assert!(staged.exists() && stub.forgets().is_empty());
        assert_eq!(add(&answers).await.unwrap().id, "t1");
        assert_eq!(lib.track_status("t1").await, "Promoted");
    }

    #[tokio::test]
    async fn a_promote_whose_file_is_gone_leaves_the_track_pending() {
        let lib = Library::new().await;
        lib.pending_track(
            "t1",
            "alice-music",
            "Explore",
            &lib.root.join("music/alice/Discovery/Explore/gone.flac"),
            None,
        )
        .await;
        let effects: Arc<dyn DiscoveryEffects> = Arc::new(TestDiscovery::default());
        assert_eq!(
            promote(
                &lib.db,
                &effects,
                &stub_queue().0,
                &lib.alice(),
                "t1",
                Replace::Guarded(Origin::Ui)
            )
            .await
            .unwrap_err(),
            NotDone::Claimed(promote_file_gone())
        );
        assert_eq!(lib.track_status("t1").await, "Pending");
    }

    #[tokio::test]
    async fn seasonal_tracks_expire_by_seasonal_expiry_not_rolling_lifetime() {
        let lib = Library::new().await;
        let folder = Folder::get_by_id_in(&lib.db, "alice-music")
            .await
            .unwrap()
            .unwrap();
        let make_file = |rel: &str| {
            let p = lib
                .root
                .join("music/alice/Discovery/Seasonal")
                .join(rel);
            std::fs::create_dir_all(p.parent().unwrap()).unwrap();
            std::fs::write(&p, b"audio").unwrap();
            p
        };

        // 1. Track created 10 days ago (past 7-day rolling default) with contextual_mix_states.expires_at
        //    in the future (2027-01-05): must NOT expire on 2026-12-05, MUST expire on 2027-01-05.
        let future_path = make_file("winter_holiday/01.flac");
        sqlx::query(
            "INSERT INTO discovery_tracks \
                (id, title, artist, album, path, folder_id, profile, status, created_at, pack_slug) \
             VALUES ('t-seas-future', 'Snow', 'Choir', 'Winter', ?, 'alice-music', \
                     'Seasonal:winter_holiday', 'Pending', '2026-11-25 12:00:00', 'winter_holiday')",
        )
        .bind(future_path.to_string_lossy().as_ref())
        .execute(&lib.db)
        .await
        .unwrap();
        ContextualMixStateRow::upsert_playlist_id_in(
            &lib.db,
            "alice",
            "winter_holiday",
            None,
            Some("2027-01-05"),
        )
        .await
        .unwrap();

        // 2. Track belonging to an expired seasonal pack (expires_at = 2026-11-08): MUST expire on 2026-12-05.
        let past_path = make_file("halloween/01.flac");
        sqlx::query(
            "INSERT INTO discovery_tracks \
                (id, title, artist, album, path, folder_id, profile, status, created_at, pack_slug) \
             VALUES ('t-seas-past', 'Spooky', 'Ghosts', 'Hallows', ?, 'alice-music', \
                     'Seasonal:halloween', 'Pending', '2026-10-20 12:00:00', 'halloween')",
        )
        .bind(past_path.to_string_lossy().as_ref())
        .execute(&lib.db)
        .await
        .unwrap();
        ContextualMixStateRow::upsert_playlist_id_in(
            &lib.db,
            "alice",
            "halloween",
            None,
            Some("2026-11-08"),
        )
        .await
        .unwrap();

        // 3. Unknown seasonal slug falls back to 30 days (NOT 7 days): created 10 days ago stays pending on Dec 5.
        let unknown_path = make_file("custom_unknown/01.flac");
        sqlx::query(
            "INSERT INTO discovery_tracks \
                (id, title, artist, album, path, folder_id, profile, status, created_at, pack_slug) \
             VALUES ('t-seas-unknown', 'Solstice', 'Folk', 'Mid', ?, 'alice-music', \
                     'Seasonal:custom_unknown', 'Pending', '2026-11-25 12:00:00', 'custom_unknown')",
        )
        .bind(unknown_path.to_string_lossy().as_ref())
        .execute(&lib.db)
        .await
        .unwrap();

        let expirable = HashSet::from([
            "t-seas-future".to_string(),
            "t-seas-past".to_string(),
            "t-seas-unknown".to_string(),
        ]);
        let (queue, _stub) = stub_queue();
        let lifetimes = HashMap::new(); // default rolling = 7 days

        // Dec 5, 2026: 10 days after Nov 25 creation; only the already-expired halloween track expires.
        let dec_5 = "2026-12-05T12:00:00Z".parse::<DateTime<Utc>>().unwrap();
        assert_eq!(
            expire_in(&lib.db, &queue, &folder, &lifetimes, dec_5, &expirable).await,
            Ok(1)
        );
        assert_eq!(lib.track_status("t-seas-past").await, "Removed");
        assert!(!past_path.exists());
        assert_eq!(lib.track_status("t-seas-future").await, "Pending");
        assert!(future_path.exists());
        assert_eq!(lib.track_status("t-seas-unknown").await, "Pending");
        assert!(unknown_path.exists());

        // Jan 5, 2027 (at expires_at) + past 30-day fallback for unknown slug: both remaining tracks expire.
        let jan_5 = "2027-01-05T00:00:00Z".parse::<DateTime<Utc>>().unwrap();
        assert_eq!(
            expire_in(&lib.db, &queue, &folder, &lifetimes, jan_5, &expirable).await,
            Ok(2)
        );
        assert_eq!(lib.track_status("t-seas-future").await, "Removed");
        assert!(!future_path.exists());
        assert_eq!(lib.track_status("t-seas-unknown").await, "Removed");
        assert!(!unknown_path.exists());
    }

    #[tokio::test]
    async fn stale_seasonal_state_expiry_never_prematurely_expires_active_tracks() {
        let lib = Library::new().await;
        let folder = Folder::get_by_id_in(&lib.db, "alice-music")
            .await
            .unwrap()
            .unwrap();
        let make_file = |rel: &str| {
            let p = lib
                .root
                .join("music/alice/Discovery/Seasonal")
                .join(rel);
            std::fs::create_dir_all(p.parent().unwrap()).unwrap();
            std::fs::write(&p, b"audio").unwrap();
            p
        };

        // 1. Newly staged winter_holiday track (Nov 25, 2026) while contextual_mix_states still
        //    holds last year's stale expires_at (2026-01-05 <= created_at). Must use computed
        //    window end + cleanup_grace_days (2027-01-05) and NOT expire on Dec 5, 2026.
        let stale_prev_year_path = make_file("winter_holiday/01.flac");
        sqlx::query(
            "INSERT INTO discovery_tracks \
                (id, title, artist, album, path, folder_id, profile, status, created_at, pack_slug) \
             VALUES ('t-stale-prev', 'Snowfall', 'Choir', 'Winter', ?, 'alice-music', \
                     'Seasonal:winter_holiday', 'Pending', '2026-11-25 12:00:00', 'winter_holiday')",
        )
        .bind(stale_prev_year_path.to_string_lossy().as_ref())
        .execute(&lib.db)
        .await
        .unwrap();
        ContextualMixStateRow::upsert_playlist_id_in(
            &lib.db,
            "alice",
            "winter_holiday",
            None,
            Some("2026-01-05"),
        )
        .await
        .unwrap();

        // 2. Active new_years_eve track (Dec 29, 2026) whose state.expires_at is slightly after
        //    created_at (2026-12-31) but earlier than the calendar window end + grace (2027-01-08).
        //    Must prefer the later calendar window expiry (2027-01-08).
        let stale_early_path = make_file("new_years_eve/01.flac");
        sqlx::query(
            "INSERT INTO discovery_tracks \
                (id, title, artist, album, path, folder_id, profile, status, created_at, pack_slug) \
             VALUES ('t-stale-early', 'Countdown', 'Disco', 'NYE', ?, 'alice-music', \
                     'Seasonal:new_years_eve', 'Pending', '2026-12-29 12:00:00', 'new_years_eve')",
        )
        .bind(stale_early_path.to_string_lossy().as_ref())
        .execute(&lib.db)
        .await
        .unwrap();
        ContextualMixStateRow::upsert_playlist_id_in(
            &lib.db,
            "alice",
            "new_years_eve",
            None,
            Some("2026-12-31"),
        )
        .await
        .unwrap();

        // 3. Unknown seasonal slug (no CalendarWindow) with stale state.expires_at <= created_at:
        //    must ignore the stale timestamp and fall back to 30 days (2026-12-25 12:00:00Z).
        let stale_unknown_path = make_file("custom_stale/01.flac");
        sqlx::query(
            "INSERT INTO discovery_tracks \
                (id, title, artist, album, path, folder_id, profile, status, created_at, pack_slug) \
             VALUES ('t-stale-unknown', 'Frost', 'Synth', 'Custom', ?, 'alice-music', \
                     'Seasonal:custom_stale', 'Pending', '2026-11-25 12:00:00', 'custom_stale')",
        )
        .bind(stale_unknown_path.to_string_lossy().as_ref())
        .execute(&lib.db)
        .await
        .unwrap();
        ContextualMixStateRow::upsert_playlist_id_in(
            &lib.db,
            "alice",
            "custom_stale",
            None,
            Some("2025-12-31"),
        )
        .await
        .unwrap();

        // 4. Valid state.expires_at LATER than calendar window expiry: takes the later of the two.
        let extended_path = make_file("cozy_winter/01.flac");
        sqlx::query(
            "INSERT INTO discovery_tracks \
                (id, title, artist, album, path, folder_id, profile, status, created_at, pack_slug) \
             VALUES ('t-extended', 'Hearth', 'Folk', 'Cozy', ?, 'alice-music', \
                     'Seasonal:cozy_winter', 'Pending', '2027-01-04 12:00:00', 'cozy_winter')",
        )
        .bind(extended_path.to_string_lossy().as_ref())
        .execute(&lib.db)
        .await
        .unwrap();
        // cozy_winter window ends Feb 6 + 5 grace = Feb 11, 2027; state extends it to Feb 20, 2027.
        ContextualMixStateRow::upsert_playlist_id_in(
            &lib.db,
            "alice",
            "cozy_winter",
            None,
            Some("2027-02-20"),
        )
        .await
        .unwrap();

        let expirable = HashSet::from([
            "t-stale-prev".to_string(),
            "t-stale-early".to_string(),
            "t-stale-unknown".to_string(),
            "t-extended".to_string(),
        ]);
        let (queue, _stub) = stub_queue();
        let lifetimes = HashMap::new();

        // Dec 5, 2026: nothing expires even though winter_holiday and custom_stale have stale
        // previous-year expires_at timestamps.
        let dec_5 = "2026-12-05T12:00:00Z".parse::<DateTime<Utc>>().unwrap();
        assert_eq!(
            expire_in(&lib.db, &queue, &folder, &lifetimes, dec_5, &expirable).await,
            Ok(0)
        );
        assert!(stale_prev_year_path.exists());
        assert!(stale_early_path.exists());
        assert!(stale_unknown_path.exists());

        // Jan 1, 2027: custom_stale passed its 30-day fallback (Dec 25), while winter_holiday
        // (until Jan 5) and new_years_eve (until Jan 8) stay protected despite stale state rows.
        let jan_1 = "2027-01-01T12:00:00Z".parse::<DateTime<Utc>>().unwrap();
        assert_eq!(
            expire_in(&lib.db, &queue, &folder, &lifetimes, jan_1, &expirable).await,
            Ok(1)
        );
        assert_eq!(lib.track_status("t-stale-unknown").await, "Removed");
        assert!(!stale_unknown_path.exists());
        assert_eq!(lib.track_status("t-stale-prev").await, "Pending");
        assert_eq!(lib.track_status("t-stale-early").await, "Pending");

        // Jan 5, 2027: winter_holiday hits end-of-season + grace and cleans up; new_years_eve stays.
        let jan_5 = "2027-01-05T00:00:00Z".parse::<DateTime<Utc>>().unwrap();
        assert_eq!(
            expire_in(&lib.db, &queue, &folder, &lifetimes, jan_5, &expirable).await,
            Ok(1)
        );
        assert_eq!(lib.track_status("t-stale-prev").await, "Removed");
        assert!(!stale_prev_year_path.exists());
        assert_eq!(lib.track_status("t-stale-early").await, "Pending");

        // Jan 8, 2027: new_years_eve hits end-of-season + grace and cleans up.
        let jan_8 = "2027-01-08T00:00:00Z".parse::<DateTime<Utc>>().unwrap();
        assert_eq!(
            expire_in(&lib.db, &queue, &folder, &lifetimes, jan_8, &expirable).await,
            Ok(1)
        );
        assert_eq!(lib.track_status("t-stale-early").await, "Removed");
        assert!(!stale_early_path.exists());

        // Feb 12, 2027: past cozy_winter window end (Feb 11), but extended state expiry (Feb 20)
        // keeps it until Feb 20.
        let feb_12 = "2027-02-12T00:00:00Z".parse::<DateTime<Utc>>().unwrap();
        assert_eq!(
            expire_in(&lib.db, &queue, &folder, &lifetimes, feb_12, &expirable).await,
            Ok(0)
        );
        assert_eq!(lib.track_status("t-extended").await, "Pending");

        let feb_20 = "2027-02-20T00:00:00Z".parse::<DateTime<Utc>>().unwrap();
        assert_eq!(
            expire_in(&lib.db, &queue, &folder, &lifetimes, feb_20, &expirable).await,
            Ok(1)
        );
        assert_eq!(lib.track_status("t-extended").await, "Removed");
        assert!(!extended_path.exists());
    }

    #[tokio::test]
    async fn no_seasonal_song_goes_by_itself_before_its_season_ends() {
        use crate::core::contextual::{
            delete_mix_definition_in, set_mix_enabled_in, upsert_mix_definition_in,
        };

        let lib = Library::new().await;
        let alice = crate::core::test_ctx("alice");
        let mix = |slug: &str, window: Option<CalendarWindow>| {
            serde_json::from_value(serde_json::json!({
                "slug": slug, "kind": "seasonal", "custom_name": slug,
                "theme_tags": ["polka"], "calendar_window": window,
            }))
            .unwrap()
        };
        let stage = |slug: &'static str, created: &'static str| {
            let lib = &lib;
            async move {
                let path = lib.root.join(format!("music/alice/Discovery/Seasonal/{slug}/1.flac"));
                std::fs::create_dir_all(path.parent().unwrap()).unwrap();
                std::fs::write(&path, b"audio").unwrap();
                lib.pending_track(slug, "alice-music", slug, &path, None).await;
                sqlx::query(
                    "UPDATE discovery_tracks SET created_at = ?, pack_slug = ?2 WHERE id = ?2",
                )
                .bind(created)
                .bind(slug)
                .execute(&lib.db)
                .await
                .unwrap();
            }
        };
        let (queue, _stub) = stub_queue();
        let folder = Folder::get_by_id_in(&lib.db, "alice-music").await.unwrap().unwrap();
        let expired = |now: &'static str| {
            let (lib, queue, folder) = (&lib, &queue, &folder);
            async move {
                let all = DiscoveryTrackRow::get_pending_by_folder_in(&lib.db, &folder.id);
                let all = all.await.unwrap().into_iter().map(|t| t.id).collect();
                let now = now.parse().unwrap();
                expire_in(&lib.db, queue, folder, &HashMap::new(), now, &all).await.unwrap()
            }
        };

        // Without a calendar the season lasts until the listener turns the mix off.
        upsert_mix_definition_in(&lib.db, &alice, mix("endless", None)).await.unwrap();
        stage("endless", "2026-01-10 12:00:00").await;
        assert_eq!(expired("2026-12-24T12:00:00Z").await, 0);

        // A season of eight months, whose stored end is from before the listener made it longer.
        let window = CalendarWindow::new(3, 1, 10, 31, 5);
        upsert_mix_definition_in(&lib.db, &alice, mix("long", Some(window))).await.unwrap();
        ContextualMixStateRow::upsert_playlist_id_in(
            &lib.db, "alice", "long", None, Some("2026-06-05"),
        )
        .await
        .unwrap();
        stage("long", "2026-03-05 12:00:00").await;
        assert_eq!(expired("2026-10-31T12:00:00Z").await, 0);

        // The listener deletes the mix: its songs keep the end it had.
        let window = CalendarWindow::new(9, 1, 11, 30, 5);
        upsert_mix_definition_in(&lib.db, &alice, mix("gone", Some(window))).await.unwrap();
        ContextualMixStateRow::upsert_playlist_id_in(
            &lib.db, "alice", "gone", Some("pl"), Some("2026-12-05"),
        )
        .await
        .unwrap();
        stage("gone", "2026-09-05 12:00:00").await;
        delete_mix_definition_in(&lib.db, &alice, "gone").await.unwrap();
        assert_eq!(expired("2026-10-31T12:00:00Z").await, 0);

        // Nothing goes while the seasons cannot be read.
        sqlx::query("ALTER TABLE contextual_mix_states RENAME TO away").execute(&lib.db).await.unwrap();
        assert_eq!(expired("2027-12-24T12:00:00Z").await, 0);
        sqlx::query("ALTER TABLE away RENAME TO contextual_mix_states").execute(&lib.db).await.unwrap();

        assert_eq!(expired("2026-11-05T00:00:00Z").await, 1);
        assert_eq!(lib.track_status("long").await, "Removed");
        assert_eq!(expired("2026-12-05T00:00:00Z").await, 1);
        assert_eq!(lib.track_status("gone").await, "Removed");
        let off = shared::recommendation::SetMixEnabledRequest {
            slug: "endless".into(),
            enabled: false,
        };
        set_mix_enabled_in(&lib.db, &alice, off).await.unwrap();
        assert_eq!(expired("2026-12-24T12:00:00Z").await, 1);
    }

    /// A seasonal mix that alice made, for the tests of its end.
    fn made_mix(
        slug: &str,
        window: Option<CalendarWindow>,
    ) -> shared::recommendation::UpsertContextualMixRequest {
        serde_json::from_value(serde_json::json!({
            "slug": slug, "kind": "seasonal", "custom_name": slug,
            "theme_tags": ["polka"], "calendar_window": window,
        }))
        .unwrap()
    }

    async fn stage_seasonal(lib: &Library, slug: &str, created: &str) {
        let path = lib.root.join(format!("music/alice/Discovery/Seasonal/{slug}/1.flac"));
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(&path, b"audio").unwrap();
        lib.pending_track(slug, "alice-music", slug, &path, None).await;
        sqlx::query("UPDATE discovery_tracks SET created_at = ?, pack_slug = ?2 WHERE id = ?2")
            .bind(created)
            .bind(slug)
            .execute(&lib.db)
            .await
            .unwrap();
    }

    async fn expired_at(lib: &Library, now: &str) -> u32 {
        let (queue, _stub) = stub_queue();
        let folder = Folder::get_by_id_in(&lib.db, "alice-music").await.unwrap().unwrap();
        let pending = DiscoveryTrackRow::get_pending_by_folder_in(&lib.db, &folder.id).await.unwrap();
        let all = pending.into_iter().map(|t| t.id).collect();
        let now = now.parse().unwrap();
        let days = UserSettings::get_in(&lib.db, "alice")
            .await
            .unwrap()
            .parse_lifetime_days();
        expire_in(&lib.db, &queue, &folder, &days, now, &all).await.unwrap()
    }

    #[tokio::test]
    async fn songs_of_a_deleted_mix_stay_until_the_end_it_had_last() {
        use crate::core::contextual::{delete_mix_definition_in, upsert_mix_definition_in};

        let lib = Library::new().await;
        let alice = crate::core::test_ctx("alice");
        let until = |month| Some(CalendarWindow::new(9, 1, month, 30, 5));

        // Made longer after its songs came.
        upsert_mix_definition_in(&lib.db, &alice, made_mix("longer", until(9))).await.unwrap();
        ContextualMixStateRow::upsert_playlist_id_in(
            &lib.db, "alice", "longer", None, Some("2026-10-05"),
        )
        .await
        .unwrap();
        stage_seasonal(&lib, "longer", "2026-09-05 12:00:00").await;
        upsert_mix_definition_in(&lib.db, &alice, made_mix("longer", until(11))).await.unwrap();
        // It had no dates when its songs came, so no end was stored.
        upsert_mix_definition_in(&lib.db, &alice, made_mix("dated", None)).await.unwrap();
        stage_seasonal(&lib, "dated", "2026-09-05 12:00:00").await;
        upsert_mix_definition_in(&lib.db, &alice, made_mix("dated", until(11))).await.unwrap();
        // It lost its dates: 30 days from the download count, not the end from before.
        upsert_mix_definition_in(&lib.db, &alice, made_mix("undated", until(9))).await.unwrap();
        ContextualMixStateRow::upsert_playlist_id_in(
            &lib.db, "alice", "undated", None, Some("2026-10-05"),
        )
        .await
        .unwrap();
        stage_seasonal(&lib, "undated", "2026-09-25 12:00:00").await;
        upsert_mix_definition_in(&lib.db, &alice, made_mix("undated", None)).await.unwrap();

        for slug in ["longer", "dated", "undated"] {
            delete_mix_definition_in(&lib.db, &alice, slug).await.unwrap();
        }
        assert_eq!(expired_at(&lib, "2026-10-25T11:00:00Z").await, 0);
        assert_eq!(expired_at(&lib, "2026-10-25T12:00:00Z").await, 1);
        assert_eq!(lib.track_status("undated").await, "Removed");
        assert_eq!(expired_at(&lib, "2026-12-04T23:00:00Z").await, 0);
        assert_eq!(expired_at(&lib, "2026-12-05T00:00:00Z").await, 2);
    }

    #[tokio::test]
    async fn a_mix_without_dates_ends_when_seasonal_mixes_are_turned_off() {
        let lib = Library::new().await;
        let alice = crate::core::test_ctx("alice");
        crate::core::contextual::upsert_mix_definition_in(&lib.db, &alice, made_mix("endless", None))
            .await
            .unwrap();
        stage_seasonal(&lib, "endless", "2026-01-10 12:00:00").await;
        assert_eq!(expired_at(&lib, "2026-12-24T12:00:00Z").await, 0);

        let off = crate::models::user_settings::UpdateUserSettings {
            discovery_seasonal_enabled: Some(false),
            ..Default::default()
        };
        UserSettings::upsert_in(&lib.db, "alice", off).await.unwrap();
        assert_eq!(expired_at(&lib, "2026-02-09T11:00:00Z").await, 0);
        assert_eq!(expired_at(&lib, "2026-02-09T12:00:00Z").await, 1);
    }

    #[tokio::test]
    async fn seasonal_import_survives_a_description_edit_but_not_a_new_theme() {
        use crate::core::contextual::{lock_seasonal_import, upsert_mix_definition_in};

        let lib = Library::new().await;
        let alice = crate::core::test_ctx("alice");
        let slug = "autumnsongs";
        let before = upsert_mix_definition_in(&lib.db, &alice, made_mix(slug, None))
            .await
            .unwrap();
        let mut edited = made_mix(slug, None);
        edited.custom_description = Some("Evenings by the fire".into());
        upsert_mix_definition_in(&lib.db, &alice, edited.clone())
            .await
            .unwrap();
        assert!(lock_seasonal_import(&lib.db, &alice.user_id, &before)
            .await
            .unwrap()
            .is_some());

        edited.theme_tags = vec!["jazz".into()];
        upsert_mix_definition_in(&lib.db, &alice, edited)
            .await
            .unwrap();
        assert!(lock_seasonal_import(&lib.db, &alice.user_id, &before)
            .await
            .unwrap()
            .is_none());
    }

    #[tokio::test]
    async fn seasonal_import_respects_a_mute_or_account_switch_during_download() {
        use crate::core::contextual::{
            lock_seasonal_import, set_mix_enabled_in, upsert_mix_definition_in,
        };

        let lib = Library::new().await;
        let alice = crate::core::test_ctx("alice");
        let slug = "mutedsongs";
        let before = upsert_mix_definition_in(&lib.db, &alice, made_mix(slug, None))
            .await
            .unwrap();
        let toggle = |enabled| shared::recommendation::SetMixEnabledRequest {
            slug: slug.into(),
            enabled,
        };
        set_mix_enabled_in(&lib.db, &alice, toggle(false))
            .await
            .unwrap();
        assert!(lock_seasonal_import(&lib.db, &alice.user_id, &before)
            .await
            .unwrap()
            .is_none());

        set_mix_enabled_in(&lib.db, &alice, toggle(true))
            .await
            .unwrap();
        assert!(lock_seasonal_import(&lib.db, &alice.user_id, &before)
            .await
            .unwrap()
            .is_some());
        let off = crate::models::user_settings::UpdateUserSettings {
            discovery_seasonal_enabled: Some(false),
            ..Default::default()
        };
        UserSettings::upsert_in(&lib.db, &alice.user_id, off)
            .await
            .unwrap();
        assert!(lock_seasonal_import(&lib.db, &alice.user_id, &before)
            .await
            .unwrap()
            .is_none());
    }

    async fn change_while_cleanup_waits(
        lib: &Library,
        id: &str,
        update: UpdateUserSettings,
    ) -> u32 {
        let lock = crate::core::ratings::lock_rating(id).await;
        let expiry = expired_at(lib, "2026-10-25T12:00:00Z");
        tokio::pin!(expiry);
        // The registry holds only weak references. The second owner is the waiting worker.
        let mutex = tokio::sync::OwnedMutexGuard::mutex(&lock);
        let waiting = async {
            while std::sync::Arc::strong_count(mutex) == 1 {
                tokio::task::yield_now().await;
            }
        };
        tokio::select! {
            _ = &mut expiry => panic!("cleanup finished before checking the rating"),
            result = tokio::time::timeout(std::time::Duration::from_secs(5), waiting) => result.unwrap(),
        }
        UserSettings::upsert_in(&lib.db, "alice", update)
            .await
            .unwrap();
        drop(lock);
        expiry.await
    }

    async fn check_rolling_expiry(id: &str, update: UpdateUserSettings) {
        let lib = Library::new().await;
        let rel = "alice/Discovery/Balanced/01.flac";
        let path = lib.root.join("music").join(rel);
        lib.write(rel, b"audio");
        lib.pending_track(id, "alice-music", "Balanced", &path, None)
            .await;
        sqlx::query("UPDATE discovery_tracks SET created_at = '2026-10-17 12:00:00' WHERE id = ?")
            .bind(id)
            .execute(&lib.db)
            .await
            .unwrap();

        let expired = change_while_cleanup_waits(&lib, id, update).await;
        assert!(path.exists());
        assert_eq!(expired, 0);
        assert_eq!(expired_at(&lib, "2026-10-25T12:00:00Z").await, 0);
        assert_eq!(lib.track_status(id).await, "Pending");
        assert_eq!(std::fs::read(&path).unwrap(), b"audio");

        let resume = UpdateUserSettings {
            discovery_enabled: Some(true),
            ..Default::default()
        };
        UserSettings::upsert_in(&lib.db, "alice", resume).await.unwrap();
        assert_eq!(expired_at(&lib, "2026-11-17T12:00:00Z").await, 1);
        assert_eq!(expired_at(&lib, "2026-11-17T12:00:00Z").await, 0);
        assert!(!path.exists());
        assert_eq!(lib.track_status(id).await, "Removed");
    }

    #[tokio::test]
    async fn extending_the_review_period_while_cleanup_waits_protects_the_file() {
        let update = UpdateUserSettings {
            discovery_lifetime_days: Some(r#"{"Conservative":7,"Balanced":30,"Adventurous":7}"#.into()),
            ..Default::default()
        };
        check_rolling_expiry("rolling_longer", update).await;
    }

    #[tokio::test]
    async fn disabling_discovery_while_cleanup_waits_protects_the_file() {
        let update = UpdateUserSettings {
            discovery_enabled: Some(false),
            ..Default::default()
        };
        check_rolling_expiry("rolling_disabled", update).await;
    }

    #[tokio::test]
    async fn disabling_discovery_while_cleanup_waits_protects_the_file_of_an_expired_pack() {
        let lib = Library::new().await;
        let slug = "old_pack";
        stage_seasonal(&lib, slug, "2026-09-05 12:00:00").await;
        let update = UpdateUserSettings {
            discovery_enabled: Some(false),
            ..Default::default()
        };
        assert_eq!(change_while_cleanup_waits(&lib, slug, update).await, 0);
        assert_eq!(lib.track_status(slug).await, "Pending");
        assert!(lib
            .root
            .join(format!("music/alice/Discovery/Seasonal/{slug}/1.flac"))
            .exists());
    }

    #[tokio::test]
    async fn seasonal_reenable_while_cleanup_waits_protects_the_file() {
        let lib = Library::new().await;
        let alice = crate::core::test_ctx("alice");
        let slug = "waiting";
        crate::core::contextual::upsert_mix_definition_in(&lib.db, &alice, made_mix(slug, None))
            .await
            .unwrap();
        stage_seasonal(&lib, slug, "2026-09-05 12:00:00").await;
        let setting = |enabled| UpdateUserSettings {
            discovery_seasonal_enabled: Some(enabled),
            ..Default::default()
        };
        UserSettings::upsert_in(&lib.db, "alice", setting(false))
            .await
            .unwrap();
        let count = change_while_cleanup_waits(&lib, slug, setting(true)).await;
        assert!(lib
            .root
            .join(format!("music/alice/Discovery/Seasonal/{slug}/1.flac"))
            .exists());
        assert_eq!(count, 0);
        assert_eq!(lib.track_status(slug).await, "Pending");
    }

    #[tokio::test]
    async fn seasonal_recreated_mix_starts_empty() {
        use crate::core::contextual::{delete_mix_definition_in, upsert_mix_definition_in};

        let lib = Library::new().await;
        let alice = crate::core::test_ctx("alice");
        let slug = "again";
        upsert_mix_definition_in(&lib.db, &alice, made_mix(slug, None))
            .await
            .unwrap();
        stage_seasonal(&lib, slug, "2025-09-05 12:00:00").await;
        let dest = lib.root.join("music/alice/kept.flac");
        std::fs::rename(
            lib.root
                .join(format!("music/alice/Discovery/Seasonal/{slug}/1.flac")),
            &dest,
        )
        .unwrap();
        sqlx::query(
            "UPDATE discovery_tracks SET status='Promoted', song_id='kept', promoted_path=? WHERE id=?",
        )
        .bind(dest.to_str().unwrap())
        .bind(slug)
        .execute(&lib.db)
        .await
        .unwrap();

        let now = "2026-10-25T12:00:00Z".parse().unwrap();
        let mut edit = made_mix(slug, None);
        edit.custom_name = Some("Polka night".into());
        upsert_mix_definition_in(&lib.db, &alice, edit).await.unwrap();
        assert_eq!(
            seasonal_pack_size_in(&lib.db, "alice", "alice-music", slug, now)
                .await
                .unwrap(),
            1,
            "editing the same mix keeps the song",
        );

        delete_mix_definition_in(&lib.db, &alice, slug)
            .await
            .unwrap();
        let replacement = serde_json::from_value(serde_json::json!({
            "slug": slug, "kind": "seasonal", "custom_name": slug, "theme_tags": ["jazz"],
        }))
        .unwrap();
        upsert_mix_definition_in(&lib.db, &alice, replacement)
            .await
            .unwrap();
        assert_eq!(
            seasonal_pack_size_in(&lib.db, "alice", "alice-music", slug, now)
                .await
                .unwrap(),
            0
        );
        assert!(dest.exists());
    }

    #[tokio::test]
    async fn seasonal_song_from_before_per_track_deadlines_keeps_its_saved_end() {
        use crate::db::test_db;
        const MIGRATION: i64 = 20261231000001;
        let db = test_db::migrated_before(MIGRATION).await;
        sqlx::raw_sql(
            "INSERT INTO users (id, username, password_hash) VALUES ('old', 'old', 'x');
             INSERT INTO folders (id, user_id, name, path) VALUES ('f', 'old', 'Music', '/music');
             INSERT INTO discovery_tracks (id, title, artist, album, path, folder_id, created_at, pack_slug)
                 VALUES ('song', 'Snow', 'Lark', '', '/music/Discovery/Seasonal/frost/1.flac',
                         'f', '2026-09-05 12:00:00', 'frost');
             INSERT INTO contextual_mix_states (id, user_id, slug, expires_at)
                 VALUES ('s', 'old', 'frost', '2026-12-05');",
        )
        .execute(&db)
        .await
        .unwrap();
        test_db::apply_from(&db, MIGRATION).await;
        let pending = DiscoveryTrackRow::get_pending_by_folder_in(&db, "f")
            .await
            .unwrap();
        let seasons = SeasonalExpiryLookup::load_for_tracks_in(&db, "old", &pending).await;
        assert_eq!(
            expires_at_with_seasonal(&pending[0], &HashMap::new(), &seasons),
            Some("2026-12-05T00:00:00Z".parse().unwrap()),
        );
    }

    #[tokio::test]
    async fn seasonal_deletion_respects_separate_seasons() {
        use crate::core::contextual::{delete_mix_definition_in, upsert_mix_definition_in};

        let lib = Library::new().await;
        let alice = crate::core::test_ctx("alice");
        let slug = "separateseasons";
        upsert_mix_definition_in(&lib.db, &alice, made_mix(slug, None))
            .await
            .unwrap();
        stage_seasonal(&lib, slug, "2025-09-05 12:00:00").await;
        let path = lib
            .root
            .join("music/alice/Discovery/Seasonal/separateseasons/2.flac");
        std::fs::write(&path, b"audio").unwrap();
        lib.pending_track("second", "alice-music", slug, &path, None)
            .await;
        sqlx::query("UPDATE discovery_tracks SET pack_slug=?, created_at='2026-09-05 12:00:00' WHERE id='second'")
            .bind(slug).execute(&lib.db).await.unwrap();
        let dates = Some(CalendarWindow::new(9, 1, 11, 30, 5));
        upsert_mix_definition_in(&lib.db, &alice, made_mix(slug, dates))
            .await
            .unwrap();
        delete_mix_definition_in(&lib.db, &alice, slug)
            .await
            .unwrap();
        assert_eq!(expired_at(&lib, "2026-10-25T12:00:00Z").await, 1);
        assert_eq!(lib.track_status(slug).await, "Removed");
        assert_eq!(lib.track_status("second").await, "Pending");
        assert_eq!(expired_at(&lib, "2026-12-05T00:00:00Z").await, 1);
    }

    #[tokio::test]
    async fn seasonal_deleting_another_listeners_mix_does_not_change_my_deadline() {
        use crate::core::contextual::{delete_mix_definition_in, upsert_mix_definition_in};
        let lib = Library::new().await;
        let alice = crate::core::test_ctx("alice");
        let bob = crate::core::test_ctx("bob");
        let slug = "apple_harvest";
        upsert_mix_definition_in(
            &lib.db,
            &alice,
            made_mix(slug, Some(CalendarWindow::new(9, 1, 11, 30, 5))),
        )
        .await
        .unwrap();
        ContextualMixStateRow::upsert_playlist_id_in(
            &lib.db,
            "alice",
            slug,
            None,
            Some("2026-12-05"),
        )
        .await
        .unwrap();
        stage_seasonal(&lib, slug, "2026-09-05 12:00:00").await;
        delete_mix_definition_in(&lib.db, &alice, slug)
            .await
            .unwrap();
        assert_eq!(expired_at(&lib, "2026-10-25T12:00:00Z").await, 0);
        // An explicit name cannot take over a staged folder either, even for its owner.
        assert!(
            upsert_mix_definition_in(&lib.db, &alice, made_mix(slug, None))
                .await
                .is_err()
        );
        let mut mix = made_mix("Apple Harvest", None);
        mix.slug.clear();
        let other = upsert_mix_definition_in(&lib.db, &bob, mix).await.unwrap();
        assert_eq!(other.slug, "apple_harvest_2");
        delete_mix_definition_in(&lib.db, &bob, &other.slug)
            .await
            .unwrap();
        assert_eq!(expired_at(&lib, "2026-10-25T12:00:00Z").await, 0);
        assert_eq!(expired_at(&lib, "2026-12-05T00:00:00Z").await, 1);
        upsert_mix_definition_in(&lib.db, &alice, made_mix(slug, None))
            .await
            .unwrap();
    }

    #[tokio::test]
    async fn seasonal_import_rechecks_the_definition_and_preserves_a_new_playlist() {
        use crate::core::contextual::{
            delete_mix_definition_in, lock_current_mix, upsert_mix_definition_in,
        };
        let lib = Library::new().await;
        let alice = crate::core::test_ctx("alice");
        let slug = "apple_harvest";
        upsert_mix_definition_in(&lib.db, &alice, made_mix(slug, None))
            .await
            .unwrap();
        let before = ContextualMixDefinitionRow::current_in(&lib.db, slug)
            .await
            .unwrap()
            .unwrap();
        assert!(lock_current_mix(&lib.db, &before).await.unwrap().is_some());
        upsert_mix_definition_in(
            &lib.db,
            &alice,
            made_mix(slug, Some(CalendarWindow::new(9, 1, 11, 30, 5))),
        )
        .await
        .unwrap();
        assert!(lock_current_mix(&lib.db, &before).await.unwrap().is_none());
        let edited = ContextualMixDefinitionRow::current_in(&lib.db, slug)
            .await
            .unwrap()
            .unwrap();
        ContextualMixStateRow::upsert_playlist_id_in(&lib.db, "alice", slug, Some("new"), None)
            .await
            .unwrap();
        ContextualMixStateRow::record_generation_in(&lib.db, "alice", slug, Some("2026-12-05"))
            .await
            .unwrap();
        let state = ContextualMixStateRow::get_in(&lib.db, "alice", slug)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(state.navidrome_playlist_id.as_deref(), Some("new"));
        assert_eq!(state.expires_at.as_deref(), Some("2026-12-05"));
        delete_mix_definition_in(&lib.db, &alice, slug)
            .await
            .unwrap();
        assert!(lock_current_mix(&lib.db, &edited).await.unwrap().is_none());
    }

    #[tokio::test]
    async fn seasonal_switch_off_ignores_dates_removed_from_the_mix() {
        use crate::core::contextual::upsert_mix_definition_in;
        let lib = Library::new().await;
        let alice = crate::core::test_ctx("alice");
        let slug = "apple_harvest";
        upsert_mix_definition_in(
            &lib.db,
            &alice,
            made_mix(slug, Some(CalendarWindow::new(9, 1, 9, 30, 5))),
        )
        .await
        .unwrap();
        ContextualMixStateRow::upsert_playlist_id_in(
            &lib.db,
            "alice",
            slug,
            None,
            Some("2026-10-05"),
        )
        .await
        .unwrap();
        stage_seasonal(&lib, slug, "2026-09-25 12:00:00").await;
        upsert_mix_definition_in(&lib.db, &alice, made_mix(slug, None))
            .await
            .unwrap();
        assert_eq!(expired_at(&lib, "2026-10-06T12:00:00Z").await, 0);
        UserSettings::upsert_in(
            &lib.db,
            "alice",
            crate::models::user_settings::UpdateUserSettings {
                discovery_seasonal_enabled: Some(false),
                ..Default::default()
            },
        )
        .await
        .unwrap();
        assert_eq!(expired_at(&lib, "2026-10-06T12:00:00Z").await, 0);
        assert_eq!(expired_at(&lib, "2026-10-25T12:00:00Z").await, 1);
    }

    #[tokio::test]
    async fn seasonal_rolled_back_import_keeps_the_deleted_mix_deadline() {
        use crate::core::contextual::{delete_mix_definition_in, upsert_mix_definition_in};
        let lib = Library::new().await;
        let alice = crate::core::test_ctx("alice");
        let slug = "apple_harvest";
        upsert_mix_definition_in(
            &lib.db,
            &alice,
            made_mix(slug, Some(CalendarWindow::new(9, 1, 9, 30, 5))),
        )
        .await
        .unwrap();
        ContextualMixStateRow::upsert_playlist_id_in(
            &lib.db,
            "alice",
            slug,
            None,
            Some("2026-10-05"),
        )
        .await
        .unwrap();
        stage_seasonal(&lib, slug, "2026-09-05 12:00:00").await;
        upsert_mix_definition_in(
            &lib.db,
            &alice,
            made_mix(slug, Some(CalendarWindow::new(9, 1, 11, 30, 5))),
        )
        .await
        .unwrap();
        assert!(DiscoveryTrackRow::try_set_promoting_in(&lib.db, slug)
            .await
            .unwrap());
        delete_mix_definition_in(&lib.db, &alice, slug)
            .await
            .unwrap();
        assert_eq!(
            DiscoveryTrackRow::reset_stale_claims_in(&lib.db)
                .await
                .unwrap(),
            1
        );
        assert_eq!(expired_at(&lib, "2026-10-25T12:00:00Z").await, 0);
    }

    #[tokio::test]
    async fn get_discovery_statuses_returns_latest_lowercase_status_scoped_per_user() {
        let lib = Library::new().await;

        sqlx::query(
            "INSERT INTO discovery_tracks \
                (id, song_id, title, artist, album, path, folder_id, profile, status, created_at) \
             VALUES \
             ('r1', 's-repromoted', 'A', 'Art', 'LP', '/p/1.flac', 'alice-music', 'Balanced', 'Removed', '2026-01-01 00:00:00'), \
             ('r2', 's-repromoted', 'A', 'Art', 'LP', '/p/2.flac', 'alice-music', 'Balanced', 'Promoted', '2026-02-01 00:00:00'), \
             ('r3', 's-dropped', 'B', 'Art', 'LP', '/p/3.flac', 'alice-music', 'Balanced', 'Pending', '2026-01-01 00:00:00'), \
             ('r4', 's-dropped', 'B', 'Art', 'LP', '/p/4.flac', 'alice-music', 'Balanced', 'Removed', '2026-02-01 00:00:00'), \
             ('r5', 's-tie', 'C', 'Art', 'LP', '/p/5.flac', 'alice-music', 'Balanced', 'Removed', '2026-03-01 00:00:00'), \
             ('r6', 's-tie', 'C', 'Art', 'LP', '/p/6.flac', 'alice-music', 'Balanced', 'Pending', '2026-03-01 00:00:00'), \
             ('r7', 's-expired', 'D', 'Art', 'LP', '/p/7.flac', 'alice-music', 'Balanced', 'Expired', '2026-03-01 00:00:00'), \
             ('r8', 's-bob-only', 'E', 'Art', 'LP', '/p/8.flac', 'bob-music', 'Balanced', 'Pending', '2026-04-01 00:00:00'), \
             ('r9', 's-dropped', 'B', 'Art', 'LP', '/p/9.flac', 'bob-music', 'Balanced', 'Promoted', '2026-05-01 00:00:00')",
        )
        .execute(&lib.db)
        .await
        .unwrap();

        let requested = vec![
            "s-repromoted".into(),
            " s-dropped ".into(),
            "s-tie".into(),
            "s-expired".into(),
            "s-bob-only".into(),
            "s-unknown".into(),
            "   ".into(),
            "s-repromoted".into(),
        ];
        let got = get_discovery_statuses_in(&lib.db, "alice", &requested)
            .await
            .unwrap();
        assert_eq!(got.get("s-repromoted").map(String::as_str), Some("promoted"));
        assert_eq!(got.get("s-dropped").map(String::as_str), Some("removed"));
        assert_eq!(got.get("s-tie").map(String::as_str), Some("pending"));
        assert_eq!(got.get("s-expired").map(String::as_str), Some("expired"));
        assert!(!got.contains_key("s-bob-only"));
        assert!(!got.contains_key("s-unknown"));
        assert_eq!(got.len(), 4);

        // Verify 500-ID cap is enforced cleanly.
        let mut many: Vec<String> = (0..510).map(|i| format!("s-cap-{i}")).collect();
        many.push("s-expired".into());
        let capped = get_discovery_statuses_in(&lib.db, "alice", &many)
            .await
            .unwrap();
        assert!(
            !capped.contains_key("s-expired"),
            "IDs past the 500 unique cap must be ignored"
        );
    }

    #[tokio::test]
    async fn expire_in_and_remove_in_emit_curation_patch_dropped_events() {
        use shared::download::DownloadEvent;
        use shared::events::{CurationPatch, StateDomain};

        let lib = Library::new().await;
        let uid = format!("disc-ev-{}", uuid::Uuid::new_v4());
        sqlx::query("INSERT INTO users (id, username, password_hash, role) VALUES (?, ?, 'h', 'user')")
            .bind(&uid)
            .bind(&uid)
            .execute(&lib.db)
            .await
            .unwrap();
        let rel_dir = format!("music/{uid}");
        let folder_id = format!("{uid}-music");
        lib.folder(&uid, &folder_id, &rel_dir, false).await;
        let folder = Folder {
            id: folder_id.clone(),
            user_id: uid.clone(),
            name: "Music".into(),
            path: lib.root.join(&rel_dir).to_string_lossy().into_owned(),
        };

        let user = UserId::new(&uid);
        let sender = crate::globals::get_or_create_user_channel(&user).await;
        let mut rx = sender.subscribe();

        let exp_path = lib
            .root
            .join(&rel_dir)
            .join("Discovery/Balanced/Act/Expired.flac");
        let rem_path = lib
            .root
            .join(&rel_dir)
            .join("Discovery/Balanced/Act/Removed.flac");
        std::fs::create_dir_all(exp_path.parent().unwrap()).unwrap();
        std::fs::write(&exp_path, b"audio").unwrap();
        std::fs::write(&rem_path, b"audio").unwrap();

        sqlx::query(
            "INSERT INTO discovery_tracks \
                (id, song_id, title, artist, album, path, folder_id, profile, status, created_at) \
             VALUES \
             ('t-exp-ev', 's-exp-ev', 'Old Track', 'Act', 'LP', ?, ?, 'Balanced', 'Pending', '2026-01-01 00:00:00'), \
             ('t-rem-ev', 's-rem-ev', 'Drop Track', 'Act', 'LP', ?, ?, 'Balanced', 'Pending', '2026-01-01 00:00:00')",
        )
        .bind(exp_path.to_string_lossy().as_ref())
        .bind(&folder_id)
        .bind(rem_path.to_string_lossy().as_ref())
        .bind(&folder_id)
        .execute(&lib.db)
        .await
        .unwrap();

        let (queue, _stub) = stub_queue();
        let expirable = HashSet::from(["t-exp-ev".to_string()]);
        let now = "2026-02-01T00:00:00Z".parse::<DateTime<Utc>>().unwrap();
        assert_eq!(
            expire_in(&lib.db, &queue, &folder, &HashMap::new(), now, &expirable).await,
            Ok(1)
        );

        let mut exp_events = Vec::new();
        while let Ok(ev) = rx.try_recv() {
            exp_events.push(ev);
        }
        assert!(
            exp_events.iter().any(|ev| matches!(
                ev,
                DownloadEvent::DomainChanged {
                    domain: StateDomain::Curation,
                    curation_patch: Some(CurationPatch {
                        song_id,
                        dropped: Some(true),
                        ..
                    }),
                    ..
                } if song_id == "s-exp-ev"
            )),
            "expire_in must broadcast CurationPatch(dropped=true) for expired track, got: {exp_events:?}"
        );
        assert!(exp_events.iter().any(|ev| matches!(
            ev,
            DownloadEvent::DomainChanged {
                domain: StateDomain::Library,
                ..
            }
        )));
        assert!(exp_events.iter().any(|ev| matches!(
            ev,
            DownloadEvent::DomainChanged {
                domain: StateDomain::Discovery,
                ..
            }
        )));

        remove_in(&lib.db, &queue, &user, "t-rem-ev").await.unwrap();
        let mut rem_events = Vec::new();
        while let Ok(ev) = rx.try_recv() {
            rem_events.push(ev);
        }
        assert!(
            rem_events.iter().any(|ev| matches!(
                ev,
                DownloadEvent::DomainChanged {
                    domain: StateDomain::Curation,
                    curation_patch: Some(CurationPatch {
                        song_id,
                        dropped: Some(true),
                        ..
                    }),
                    ..
                } if song_id == "s-rem-ev"
            )),
            "remove_in must broadcast CurationPatch(dropped=true) for removed track, got: {rem_events:?}"
        );
        assert!(rem_events.iter().any(|ev| matches!(
            ev,
            DownloadEvent::DomainChanged {
                domain: StateDomain::Library,
                ..
            }
        )));
        assert!(rem_events.iter().any(|ev| matches!(
            ev,
            DownloadEvent::DomainChanged {
                domain: StateDomain::Discovery,
                ..
            }
        )));
    }
}
