//! A user's settings.

use crate::auth::UserCtx;
use crate::core::database_failure;
use crate::core::index::{NavidromeOf, ServerNavidrome};
use crate::core::playlists::{discovery_key, lock};
use crate::models::discovery_playlist::DiscoveryTrackRow;
use crate::models::folder::Folder;
use crate::models::user_settings::{
    UpdateUserSettings, UserSettings, ENDLESS_BATCH_SIZES, ENDLESS_FEELS,
    ENDLESS_TRIGGER_REMAININGS, LIFETIME_DAYS, PROMOTE_THRESHOLDS, TRACK_COUNTS,
};
use serde_json::Value;
use shared::failure::{Failure, FailureCode, RetryAdvice, Stage};
use shared::recommendation::DiscoveryProfile;
use sqlx::SqlitePool;
use std::path::Path;

const PLAYLIST_NAME_MAX_CHARS: usize = 255;

pub async fn get(ctx: &UserCtx) -> Result<UserSettings, Failure> {
    get_in(&crate::db::DB, ctx).await
}

pub(crate) async fn get_in(db: &SqlitePool, ctx: &UserCtx) -> Result<UserSettings, Failure> {
    UserSettings::get_in(db, &ctx.user_id)
        .await
        .map_err(|e| database_failure(Stage::Input, e))
}

pub async fn update(ctx: &UserCtx, update: UpdateUserSettings) -> Result<UserSettings, Failure> {
    let outcome = update_in_detailed(
        &crate::db::DB,
        &ServerNavidrome,
        crate::config::CONFIG.navidrome_music_path(),
        ctx,
        update,
    )
    .await
    .map_err(|n| n.failure)?;
    if !outcome.empty_profiles_to_generate.is_empty() {
        crate::server_fns::discovery::start_targeted_rolling_generation(
            &ctx.user_id,
            outcome.empty_profiles_to_generate,
        )
        .await;
    }
    Ok(outcome.settings)
}

/// Result of saving settings and syncing Navidrome playlists, including any newly enabled rolling
/// discovery profiles that currently have zero pending tracks and need targeted generation.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct UpdateOutcome {
    pub settings: UserSettings,
    pub empty_profiles_to_generate: Vec<DiscoveryProfile>,
}

/// A setting `update_in` checks, named in its refusal.
#[allow(clippy::enum_variant_names)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Setting {
    DiscoveryProfiles,
    DiscoveryTrackCounts,
    DiscoveryLifetimes,
    DiscoveryPlaylistNames,
    DiscoveryPromoteThreshold,
    EndlessFeel,
    EndlessBatchSize,
    EndlessTriggerRemaining,
    ListenBrainzPublishFeedback,
    Locale,
}

/// A change `update_in` did not save: why, and the setting it refused, None when the failure is
/// not about one (the database).
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct NotSaved {
    pub failure: Failure,
    pub setting: Option<Setting>,
}

impl NotSaved {
    fn of(setting: Setting) -> impl FnOnce(Failure) -> NotSaved {
        move |failure| NotSaved {
            failure,
            setting: Some(setting),
        }
    }
}

fn refused(message: String) -> Failure {
    Failure::new(
        FailureCode::InvalidInput,
        Stage::Input,
        RetryAdvice::NotRetryable,
        message,
    )
}

fn unknown_profile(profile: &str) -> Failure {
    refused(format!(
        "Unknown discovery profile '{profile}': use Conservative, Balanced or Adventurous"
    ))
}

/// `update` with its discovery values checked against the bounds the Settings inputs carry, and
/// its playlist names trimmed (D14). Each map must name all three profiles.
pub(crate) fn checked(mut update: UpdateUserSettings) -> Result<UpdateUserSettings, NotSaved> {
    if let Some(profiles) = &update.discovery_profiles {
        let profiles_refused = NotSaved::of(Setting::DiscoveryProfiles);
        let names = || profiles.split(',').map(str::trim).filter(|p| !p.is_empty());
        if names().next().is_none() {
            return Err(profiles_refused(refused(
                "At least one discovery profile must be selected".into(),
            )));
        }
        let unknown = names().find(|p| !DiscoveryProfile::NAMES.contains(p));
        if let Some(profile) = unknown {
            return Err(profiles_refused(unknown_profile(profile)));
        }
    }
    if let Some(counts) = &update.discovery_track_count {
        let values = profile_values(counts, "track counts", Value::as_i64);
        for (profile, n) in values.map_err(NotSaved::of(Setting::DiscoveryTrackCounts))? {
            if !TRACK_COUNTS.contains(&n) {
                let (min, max) = (TRACK_COUNTS.start(), TRACK_COUNTS.end());
                return Err(NotSaved::of(Setting::DiscoveryTrackCounts)(refused(
                    format!("Discovery track count for {profile} must be {min} to {max}, not {n}"),
                )));
            }
        }
    }
    if let Some(lifetimes) = &update.discovery_lifetime_days {
        let values = profile_values(lifetimes, "lifetimes", Value::as_i64);
        for (profile, n) in values.map_err(NotSaved::of(Setting::DiscoveryLifetimes))? {
            if !LIFETIME_DAYS.contains(&n) {
                let (min, max) = (LIFETIME_DAYS.start(), LIFETIME_DAYS.end());
                return Err(NotSaved::of(Setting::DiscoveryLifetimes)(refused(format!(
                    "Discovery lifetime for {profile} must be {min} to {max} days, not {n}"
                ))));
            }
        }
    }
    if let Some(names) = &update.discovery_playlist_name {
        let names_refused = NotSaved::of(Setting::DiscoveryPlaylistNames);
        let trimmed = profile_values(names, "playlist names", |v| {
            v.as_str().map(|name| name.trim().to_string())
        });
        let trimmed = match trimmed {
            Ok(trimmed) => trimmed,
            Err(f) => return Err(names_refused(f)),
        };
        for (profile, name) in &trimmed {
            if name.is_empty() {
                return Err(names_refused(refused(format!(
                    "The discovery playlist name for {profile} is empty"
                ))));
            }
            if name.chars().count() > PLAYLIST_NAME_MAX_CHARS {
                return Err(names_refused(refused(format!(
                    "The discovery playlist name for {profile} is longer than {PLAYLIST_NAME_MAX_CHARS} characters"
                ))));
            }
        }
        let map: serde_json::Map<String, Value> = (trimmed.into_iter())
            .map(|(profile, name)| (profile.to_string(), Value::String(name)))
            .collect();
        update.discovery_playlist_name = Some(Value::Object(map).to_string());
    }
    if let Some(n) = update.discovery_promote_threshold {
        if !PROMOTE_THRESHOLDS.contains(&n) {
            let (min, max) = (PROMOTE_THRESHOLDS.start(), PROMOTE_THRESHOLDS.end());
            return Err(NotSaved::of(Setting::DiscoveryPromoteThreshold)(refused(
                format!("The discovery promote threshold must be {min} to {max}, not {n}"),
            )));
        }
    }
    if let Some(ref feel) = update.endless_feel {
        let normalized = feel.trim().to_ascii_lowercase();
        if !ENDLESS_FEELS.contains(&normalized.as_str()) {
            return Err(NotSaved::of(Setting::EndlessFeel)(refused(format!(
                "Unknown Endless feel '{feel}': use tight, balanced or adventurous"
            ))));
        }
        update.endless_feel = Some(normalized);
    }
    if let Some(n) = update.endless_batch_size {
        if !ENDLESS_BATCH_SIZES.contains(&n) {
            let (min, max) = (ENDLESS_BATCH_SIZES.start(), ENDLESS_BATCH_SIZES.end());
            return Err(NotSaved::of(Setting::EndlessBatchSize)(refused(format!(
                "Endless batch size must be {min} to {max}, not {n}"
            ))));
        }
    }
    if let Some(n) = update.endless_trigger_remaining {
        if !ENDLESS_TRIGGER_REMAININGS.contains(&n) {
            let (min, max) = (
                ENDLESS_TRIGGER_REMAININGS.start(),
                ENDLESS_TRIGGER_REMAININGS.end(),
            );
            return Err(NotSaved::of(Setting::EndlessTriggerRemaining)(refused(
                format!("Endless trigger threshold must be {min} to {max}, not {n}"),
            )));
        }
    }
    if let Some(username) = &mut update.listenbrainz_username {
        *username = username.trim().to_string();
    }
    if let Some(token) = &mut update.listenbrainz_token {
        *token = token.trim().to_string();
    }
    if let Some(ref raw_locale) = update.locale {
        match crate::models::user_settings::normalize_locale_update(raw_locale) {
            Ok(Some(canonical)) => update.locale = Some(canonical),
            Ok(None) => update.locale = Some("auto".to_string()),
            Err(msg) => return Err(NotSaved::of(Setting::Locale)(refused(msg))),
        }
    }
    Ok(update)
}

/// The value of each profile in the JSON object `json`, in profile order, read by `read`.
/// `what` names the map in a refusal.
fn profile_values<T>(
    json: &str,
    what: &str,
    read: impl Fn(&Value) -> Option<T>,
) -> Result<Vec<(&'static str, T)>, Failure> {
    let not_an_object = || {
        refused(format!(
            "Discovery {what} are not an object of profile to value"
        ))
    };
    let Ok(Value::Object(map)) = serde_json::from_str::<Value>(json) else {
        return Err(not_an_object());
    };
    if let Some(profile) = map
        .keys()
        .find(|k| !DiscoveryProfile::NAMES.contains(&k.as_str()))
    {
        return Err(unknown_profile(profile));
    }
    if DiscoveryProfile::NAMES
        .iter()
        .any(|p| !map.contains_key(*p))
    {
        return Err(refused(format!(
            "Discovery {what} must name Conservative, Balanced and Adventurous"
        )));
    }
    DiscoveryProfile::NAMES
        .iter()
        .map(|p| {
            map.get(*p)
                .and_then(&read)
                .map(|v| (*p, v))
                .ok_or_else(not_an_object)
        })
        .collect()
}

/// Checks `update`, saves it, and syncs any Navidrome smart playlists it makes stale or re-enables.
#[cfg(test)]
pub(crate) async fn update_in(
    db: &SqlitePool,
    navidrome: &dyn NavidromeOf,
    music_path: Option<&Path>,
    ctx: &UserCtx,
    update: UpdateUserSettings,
) -> Result<UserSettings, NotSaved> {
    update_in_detailed(db, navidrome, music_path, ctx, update)
        .await
        .map(|outcome| outcome.settings)
}

/// Checks `update`, saves it, syncs any Navidrome smart playlists it makes stale or re-enables,
/// and returns both the saved settings and any newly enabled empty rolling profiles that need
/// targeted generation (kept out of `update_in` so unit tests stay deterministic).
pub(crate) async fn update_in_detailed(
    db: &SqlitePool,
    navidrome: &dyn NavidromeOf,
    music_path: Option<&Path>,
    ctx: &UserCtx,
    update: UpdateUserSettings,
) -> Result<UpdateOutcome, NotSaved> {
    let mut update = checked(update)?;
    let unsaved = |failure| NotSaved {
        failure,
        setting: None,
    };
    let old = get_in(db, ctx).await.map_err(unsaved)?;
    let effective_token = match update.listenbrainz_token.as_deref() {
        Some(token) => {
            let trimmed = token.trim();
            (!trimmed.is_empty()).then_some(trimmed)
        }
        None => old
            .listenbrainz_token
            .as_deref()
            .map(str::trim)
            .filter(|t| !t.is_empty()),
    };
    if update.listenbrainz_publish_feedback == Some(true) && effective_token.is_none() {
        return Err(NotSaved::of(Setting::ListenBrainzPublishFeedback)(refused(
            "Save a ListenBrainz token before enabling feedback publishing".into(),
        )));
    }
    if effective_token.is_none()
        && update.listenbrainz_token.is_some()
        && update.listenbrainz_publish_feedback.is_none()
    {
        update.listenbrainz_publish_feedback = Some(false);
    }
    let result = UserSettings::upsert_in(db, &ctx.user_id, update.clone())
        .await
        .map_err(|e| unsaved(database_failure(Stage::Input, e)))?;
    let empty_profiles_to_generate =
        cleanup_stale_discovery_playlists(db, navidrome, music_path, ctx, &old, &update).await;

    // Re-read after cleanup/reconciliation so callers immediately see updated playlist IDs.
    let saved = UserSettings::get_in(db, &ctx.user_id)
        .await
        .unwrap_or(result);

    let discovery_changed = update.discovery_enabled.is_some()
        || update.discovery_profiles.is_some()
        || update.discovery_playlist_name.is_some()
        || update.discovery_track_count.is_some()
        || update.discovery_seasonal_enabled.is_some()
        || update.discovery_skip_live_recordings.is_some()
        || update.discovery_lifetime_days.is_some()
        || update.discovery_promote_threshold.is_some();
    let domains: &[shared::events::StateDomain] = if discovery_changed {
        &[
            shared::events::StateDomain::Settings,
            shared::events::StateDomain::Mixes,
            shared::events::StateDomain::Discovery,
            shared::events::StateDomain::Playlists,
        ]
    } else {
        &[shared::events::StateDomain::Settings]
    };
    crate::events::notify_user(&ctx.id(), domains, None, None);

    Ok(UpdateOutcome {
        settings: saved,
        empty_profiles_to_generate,
    })
}

/// Sync Navidrome smart playlists after a settings change:
/// - Re-reads live `UserSettings` under the per-user `discovery_key` lock so an older OFF
///   request queued behind a reconcile can never delete playlists newly re-enabled by a later ON
///   request.
/// - Deletes rolling discovery playlists when discovery is off or profiles were dropped.
/// - Reconciles renamed rolling playlists and re-enabled profiles with pending tracks on disk.
/// - Returns any newly enabled rolling profiles that have 0 pending rolling tracks so the caller
///   can kick off targeted rolling generation.
/// - Deletes seasonal smart playlists (never Moment playlists) when seasonal mixes are off.
/// - Reconciles seasonal smart playlists immediately when seasonal mixes are re-enabled and
///   pending seasonal tracks already exist on disk.
async fn cleanup_stale_discovery_playlists(
    db: &SqlitePool,
    navidrome: &dyn NavidromeOf,
    music_path: Option<&Path>,
    ctx: &UserCtx,
    old: &UserSettings,
    update: &UpdateUserSettings,
) -> Vec<DiscoveryProfile> {
    use crate::core::discovery::parse_profiles;
    use dioxus::logger::tracing::{info, warn};

    let discovery_disabled = update.discovery_enabled == Some(false) && old.discovery_enabled;
    let discovery_enabled_now = update.discovery_enabled == Some(true) && !old.discovery_enabled;
    let profiles_changed = update.discovery_profiles.is_some()
        && update.discovery_profiles.as_deref() != Some(&old.discovery_profiles);
    let names_changed = update
        .discovery_playlist_name
        .as_ref()
        .is_some_and(|names| names != &old.discovery_playlist_name);
    let seasonal_toggled = update.discovery_seasonal_enabled.is_some();

    let sync_profiles =
        discovery_disabled || discovery_enabled_now || profiles_changed || seasonal_toggled;
    if !sync_profiles && !names_changed {
        return Vec::new();
    }

    let user_id = ctx.user_id.as_str();
    // A reconcile or concurrent settings update may have changed settings or stored ids since
    // `old` was read, so derive every deletion/reconciliation from live DB state under this lock.
    let _reconciling = lock(&discovery_key(user_id)).await;

    let mut current = match UserSettings::get_in(db, user_id).await {
        Ok(settings) => settings,
        Err(e) => {
            warn!("Could not read current settings of user {user_id}: {e}");
            return Vec::new();
        }
    };

    let enabled_profiles = parse_profiles(&current.discovery_profiles);
    if sync_profiles {
        crate::server_fns::discovery::prune_pending_generation_profiles(
            &ctx.user_id,
            current.discovery_enabled,
            &enabled_profiles,
        );
    }

    let old_ids: std::collections::HashMap<String, String> = current
        .discovery_navidrome_playlist_id
        .as_deref()
        .and_then(|s| serde_json::from_str(s).ok())
        .unwrap_or_default();

    let profiles_to_delete: Vec<String> = if !sync_profiles || old_ids.is_empty() {
        Vec::new()
    } else if !current.discovery_enabled {
        old_ids.keys().cloned().collect()
    } else if profiles_changed {
        let new_set: std::collections::HashSet<&str> = current
            .discovery_profiles
            .split(',')
            .map(|s| s.trim())
            .collect();
        old_ids
            .keys()
            .filter(|p| !new_set.contains(p.as_str()))
            .cloned()
            .collect()
    } else {
        Vec::new()
    };

    // A rename applies even to an empty playlist. Only touch existing IDs whose
    // effective names changed, and never start generation just for a rename.
    let mut renames = Vec::new();
    if names_changed && current.discovery_enabled {
        for &profile in &enabled_profiles {
            let key = profile.name();
            let Some(id) = old_ids.get(key) else {
                continue;
            };
            let name =
                UserSettings::get_playlist_name_for_profile(&current.discovery_playlist_name, key);
            let prior =
                UserSettings::get_playlist_name_for_profile(&old.discovery_playlist_name, key);
            if name != prior {
                renames.push((id, name));
            }
        }
    }

    let newly_enabled_profiles: Vec<DiscoveryProfile> =
        if sync_profiles && current.discovery_enabled && !old.discovery_enabled {
            enabled_profiles
        } else if current.discovery_enabled && profiles_changed {
            let old_profiles = parse_profiles(&old.discovery_profiles);
            enabled_profiles
                .into_iter()
                .filter(|p| !old_profiles.contains(p))
                .collect()
        } else {
            Vec::new()
        };

    let mut folder_opt: Option<Folder> = None;
    let mut profiles_with_tracks: Vec<DiscoveryProfile> = Vec::new();
    let mut empty_profiles: Vec<DiscoveryProfile> = Vec::new();
    if !newly_enabled_profiles.is_empty() {
        match Folder::get_for_user_in(db, user_id).await {
            Ok(Some(folder)) => {
                for profile in newly_enabled_profiles {
                    let pending_count = DiscoveryTrackRow::get_pending_by_folder_and_profile_in(
                        db,
                        &folder.id,
                        profile.name(),
                    )
                    .await
                    .map(|rows| rows.len())
                    .unwrap_or(0);
                    if pending_count > 0 {
                        profiles_with_tracks.push(profile);
                    } else {
                        empty_profiles.push(profile);
                    }
                }
                folder_opt = Some(folder);
            }
            Ok(None) => {}
            Err(e) => {
                warn!("Could not read discovery folder of user {user_id}: {e}");
            }
        }
    }

    let should_cleanup_seasonal = sync_profiles
        && !current.discovery_seasonal_enabled
        && crate::core::contextual::has_stored_seasonal_playlist_ids_in(db, user_id)
            .await
            .unwrap_or(false);

    let should_reconcile_seasonal = update.discovery_seasonal_enabled == Some(true)
        && current.discovery_seasonal_enabled
        && DiscoveryTrackRow::pending_for_user_in(db, user_id)
            .await
            .map(|rows| rows.iter().any(|t| t.pack_slug.is_some()))
            .unwrap_or(false);

    if profiles_to_delete.is_empty()
        && profiles_with_tracks.is_empty()
        && renames.is_empty()
        && !should_cleanup_seasonal
        && !should_reconcile_seasonal
    {
        return empty_profiles;
    }

    let navi = match navidrome.navidrome_of(&ctx.id()).await {
        Ok(c) => c,
        Err(_) => return empty_profiles,
    };

    // A name-only PUT preserves all other fields and needs no library path.
    for (id, name) in renames {
        let change = soulbeet::navidrome::SmartPlaylistChange {
            name: Some(&name),
            rules: None,
        };
        if let Err(e) = navi.update_smart_playlist(id, &change).await {
            warn!("Could not rename discovery playlist {id} for user {user_id}: {e}");
        }
    }

    if !profiles_to_delete.is_empty() {
        // An id is forgotten only once its playlist is gone, so a failed delete is tried again on
        // the next change instead of leaving a playlist Soulful no longer knows.
        let mut deleted = Vec::new();
        for profile in &profiles_to_delete {
            if let Some(playlist_id) = old_ids.get(profile) {
                match navi.delete_smart_playlist(playlist_id).await {
                    Ok(()) => {
                        info!(
                            "Deleted stale discovery playlist '{}' ({})",
                            profile, playlist_id
                        );
                        deleted.push(profile);
                    }
                    // A non-admin's delete of an id Navidrome no longer has answers 500 "data not
                    // found" (persistence/playlist_repository.go Delete), so a read tells.
                    Err(e) => match navi.get_native_playlist(playlist_id).await {
                        Ok(None) => deleted.push(profile),
                        _ => warn!(
                            "Failed to delete playlist '{}' ({}), its id is kept: {}",
                            profile, playlist_id, e
                        ),
                    },
                }
            }
        }

        let remaining: std::collections::HashMap<String, String> = old_ids
            .into_iter()
            .filter(|(k, _)| !deleted.contains(&k))
            .collect();
        let new_json = if remaining.is_empty() {
            None
        } else {
            Some(serde_json::to_string(&remaining).unwrap_or_default())
        };
        if let Err(e) = sqlx::query(
            "UPDATE user_settings SET discovery_navidrome_playlist_id = ? WHERE user_id = ?",
        )
        .bind(&new_json)
        .bind(user_id)
        .execute(db)
        .await
        {
            warn!("Could not clear the discovery playlist ids of user {user_id}: {e}");
        } else {
            current.discovery_navidrome_playlist_id = new_json;
        }
    }

    // Resolve the Navidrome discovery place once when either rolling or seasonal playlists need
    // immediate reconciliation.
    let needs_discovery_place = !profiles_with_tracks.is_empty()
        || (!should_cleanup_seasonal && should_reconcile_seasonal);
    let discovery_place = if needs_discovery_place {
        let folder = match folder_opt {
            Some(f) => Some(f),
            None => Folder::get_for_user_in(db, user_id).await.ok().flatten(),
        };
        match folder {
            Some(folder) => crate::core::discovery::discovery_place_in(
                db, &navi, music_path, &folder,
            )
            .await
            .ok()
            .flatten(),
            None => None,
        }
    } else {
        None
    };

    if !profiles_with_tracks.is_empty() {
        if let Some(ref discovery) = discovery_place {
            if let Err(e) = crate::server_fns::discovery::reconcile_rolling_profiles_unlocked(
                db,
                &navi,
                user_id,
                &current,
                discovery,
                &profiles_with_tracks,
            )
            .await
            {
                warn!(
                    "Could not restore rolling discovery playlists after re-enabling for user {user_id}: {e}"
                );
            }
        }
    }

    if should_cleanup_seasonal {
        if let Err(e) =
            crate::core::contextual::cleanup_stale_seasonal_playlists_in(db, &navi, user_id).await
        {
            warn!("Could not clean up disabled seasonal playlists for user {user_id}: {e}");
        }
    } else if should_reconcile_seasonal {
        if let Some(ref discovery) = discovery_place {
            if let Err(e) = crate::core::contextual::reconcile_seasonal_playlists_in(
                db,
                &navi,
                user_id,
                discovery,
                chrono::Utc::now(),
            )
            .await
            {
                warn!(
                    "Could not restore seasonal playlists after re-enabling for user {user_id}: {e}"
                );
            }
        }
    }

    empty_profiles
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::core::{folder_of, test_ctx};
    use crate::db::test_db;
    use crate::models::contextual::ContextualMixStateRow;
    use crate::services::NavidromeLookupError;
    use crate::test_navidrome::{
        native_playlist, NavidromeFor, NavidromeStub, ADVENT, DISCOVERY_RULES,
    };

    const NOT_LINKED: NavidromeFor = NavidromeFor(Err(|| NavidromeLookupError::NotLinked));

    #[test]
    fn discovery_values_outside_the_settings_bounds_are_refused() {
        let counts = |json: &str| UpdateUserSettings {
            discovery_track_count: Some(json.into()),
            ..Default::default()
        };
        assert!(checked(counts(
            r#"{"Conservative":10,"Balanced":50,"Adventurous":1}"#
        ))
        .is_ok());
        let long = format!(
            r#"{{"Conservative":"Comfort Zone","Balanced":"{}","Adventurous":"Deep Cuts"}}"#,
            "x".repeat(256)
        );
        for (update, message) in [
            (counts(r#"{"Conservative":10,"Balanced":0,"Adventurous":10}"#), "Discovery track count for Balanced must be 1 to 50, not 0"),
            (counts(r#"{"Conservative":10,"Balanced":10}"#), "Discovery track counts must name Conservative, Balanced and Adventurous"),
            (counts(r#"{"Conservative":10,"Balanced":10,"Explore":10}"#), "Unknown discovery profile 'Explore': use Conservative, Balanced or Adventurous"),
            (counts("30"), "Discovery track counts are not an object of profile to value"),
            (
                UpdateUserSettings {
                    discovery_lifetime_days: Some(r#"{"Conservative":7,"Balanced":91,"Adventurous":7}"#.into()),
                    ..Default::default()
                },
                "Discovery lifetime for Balanced must be 1 to 90 days, not 91",
            ),
            (
                UpdateUserSettings { discovery_promote_threshold: Some(0), ..Default::default() },
                "The discovery promote threshold must be 1 to 5, not 0",
            ),
            (
                UpdateUserSettings { discovery_profiles: Some(String::new()), ..Default::default() },
                "At least one discovery profile must be selected",
            ),
            (
                UpdateUserSettings { discovery_profiles: Some("Conservative,Wild".into()), ..Default::default() },
                "Unknown discovery profile 'Wild': use Conservative, Balanced or Adventurous",
            ),
            (
                UpdateUserSettings {
                    discovery_playlist_name: Some(r#"{"Conservative":"Comfort Zone","Balanced":" ","Adventurous":"Deep Cuts"}"#.into()),
                    ..Default::default()
                },
                "The discovery playlist name for Balanced is empty",
            ),
            (
                UpdateUserSettings { discovery_playlist_name: Some(long), ..Default::default() },
                "The discovery playlist name for Balanced is longer than 255 characters",
            ),
        ] {
            let refused = checked(update.clone()).unwrap_err();
            let f = refused.failure;
            assert_eq!(
                (f.code, f.stage, f.message.as_str()),
                (FailureCode::InvalidInput, Stage::Input, message)
            );
            let setting = if update.discovery_track_count.is_some() {
                Setting::DiscoveryTrackCounts
            } else if update.discovery_lifetime_days.is_some() {
                Setting::DiscoveryLifetimes
            } else if update.discovery_promote_threshold.is_some() {
                Setting::DiscoveryPromoteThreshold
            } else if update.discovery_profiles.is_some() {
                Setting::DiscoveryProfiles
            } else {
                Setting::DiscoveryPlaylistNames
            };
            assert_eq!(refused.setting, Some(setting), "{message}");
        }
    }

    #[tokio::test]
    async fn a_refused_value_writes_nothing() {
        let db = test_db::migrated().await;
        folder_of(&db, "alice").await;
        let update = UpdateUserSettings {
            accept_shares: Some(false),
            discovery_promote_threshold: Some(9),
            ..Default::default()
        };
        assert!(update_in(&db, &NOT_LINKED, None, &test_ctx("alice"), update)
            .await
            .is_err());
        assert!(UserSettings::get_in(&db, "alice")
            .await
            .unwrap()
            .accept_shares);
    }

    #[tokio::test]
    async fn a_dropped_profile_has_its_discovery_playlist_deleted_and_forgotten() {
        let db = test_db::migrated().await;
        folder_of(&db, "alice").await;
        let ids = r#"{"Balanced":"9fR2kLm4NpQ7sT1vW3xY5z","Adventurous":"2kD8sP4vX7zQ1mN5bT3wYa"}"#;
        UserSettings::upsert_in(
            &db,
            "alice",
            UpdateUserSettings {
                discovery_enabled: Some(true),
                ..Default::default()
            },
        )
        .await
        .unwrap();
        sqlx::query("UPDATE user_settings SET discovery_navidrome_playlist_id = ?")
            .bind(ids)
            .execute(&db)
            .await
            .unwrap();
        let navi = NavidromeStub::start();
        let of = NavidromeFor(Ok(navi.client()));
        let update = UpdateUserSettings {
            discovery_profiles: Some("Conservative,Balanced".into()),
            ..Default::default()
        };
        let saved = update_in(&db, &of, None, &test_ctx("alice"), update).await;
        assert_eq!(saved.unwrap().discovery_profiles, "Conservative,Balanced");
        assert_eq!(
            navi.asked(),
            ["/auth/login", "/api/playlist/2kD8sP4vX7zQ1mN5bT3wYa"]
        );
        let kept = UserSettings::get_in(&db, "alice").await.unwrap();
        assert_eq!(
            kept.discovery_navidrome_playlist_id.as_deref(),
            Some(r#"{"Balanced":"9fR2kLm4NpQ7sT1vW3xY5z"}"#)
        );
        // Discovery turned off: the rest goes too.
        let off = UpdateUserSettings {
            discovery_enabled: Some(false),
            ..Default::default()
        };
        update_in(&db, &of, None, &test_ctx("alice"), off)
            .await
            .unwrap();
        assert_eq!(
            navi.asked().last().map(String::as_str),
            Some("/api/playlist/9fR2kLm4NpQ7sT1vW3xY5z")
        );
        let kept = UserSettings::get_in(&db, "alice").await.unwrap();
        assert_eq!(kept.discovery_navidrome_playlist_id, None);
    }

    #[tokio::test]
    async fn a_cleanup_deletes_the_playlist_stored_after_the_settings_were_read() {
        let db = test_db::migrated().await;
        folder_of(&db, "alice").await;
        let on = UpdateUserSettings {
            discovery_enabled: Some(true),
            ..Default::default()
        };
        let old = UserSettings::upsert_in(&db, "alice", on).await.unwrap();
        let off = UpdateUserSettings {
            discovery_enabled: Some(false),
            ..Default::default()
        };
        UserSettings::upsert_in(&db, "alice", off.clone())
            .await
            .unwrap();
        // A reconcile stores this id between the read of `old` and the cleanup.
        sqlx::query("UPDATE user_settings SET discovery_navidrome_playlist_id = ?")
            .bind(r#"{"Balanced":"9fR2kLm4NpQ7sT1vW3xY5z"}"#)
            .execute(&db)
            .await
            .unwrap();
        let navi = NavidromeStub::start();
        let of = NavidromeFor(Ok(navi.client()));
        cleanup_stale_discovery_playlists(&db, &of, None, &test_ctx("alice"), &old, &off).await;
        assert_eq!(
            navi.asked(),
            ["/auth/login", "/api/playlist/9fR2kLm4NpQ7sT1vW3xY5z"]
        );
        let kept = UserSettings::get_in(&db, "alice").await.unwrap();
        assert_eq!(kept.discovery_navidrome_playlist_id, None);
    }

    #[tokio::test]
    async fn a_playlist_whose_delete_failed_keeps_its_id_unless_navidrome_has_none() {
        let db = test_db::migrated().await;
        folder_of(&db, "alice").await;
        let on = UpdateUserSettings {
            discovery_enabled: Some(true),
            ..Default::default()
        };
        let old = UserSettings::upsert_in(&db, "alice", on).await.unwrap();
        let off = UpdateUserSettings {
            discovery_enabled: Some(false),
            ..Default::default()
        };
        UserSettings::upsert_in(&db, "alice", off.clone())
            .await
            .unwrap();
        sqlx::query("UPDATE user_settings SET discovery_navidrome_playlist_id = ?")
            .bind(format!(r#"{{"Balanced":"{ADVENT}","Adventurous":"gone"}}"#))
            .execute(&db)
            .await
            .unwrap();
        let navi = NavidromeStub::start();
        let kept_path = format!("/api/playlist/{ADVENT}");
        let playlist = native_playlist(ADVENT, "Fresh Picks", 2, false, Some(DISCOVERY_RULES));
        // Each delete fails, then the read finds the first playlist and not the second.
        navi.answer_with_status(
            &kept_path,
            &[
                (500, r#"{"error":"database is locked"}"#),
                (200, playlist.as_str()),
            ],
        );
        navi.answer_with_status(
            "/api/playlist/gone",
            &[
                (500, r#"{"error":"data not found"}"#),
                (404, r#"{"error":"playlist(id:gone) not found"}"#),
            ],
        );
        let of = NavidromeFor(Ok(navi.client()));
        cleanup_stale_discovery_playlists(&db, &of, None, &test_ctx("alice"), &old, &off).await;
        let mut asked = navi.asked();
        asked.sort();
        assert_eq!(
            asked,
            [
                kept_path.as_str(),
                kept_path.as_str(),
                "/api/playlist/gone",
                "/api/playlist/gone",
                "/auth/login"
            ]
        );
        let kept = UserSettings::get_in(&db, "alice").await.unwrap();
        assert_eq!(
            kept.discovery_navidrome_playlist_id,
            Some(format!(r#"{{"Balanced":"{ADVENT}"}}"#))
        );
    }

    #[tokio::test]
    async fn accept_shares_can_be_toggled() {
        let db = test_db::migrated().await;
        folder_of(&db, "bob").await;
        let bob = test_ctx("bob");
        assert!(get_in(&db, &bob).await.unwrap().accept_shares);
        let saved = update_in(
            &db,
            &NOT_LINKED,
            None,
            &bob,
            UpdateUserSettings {
                accept_shares: Some(false),
                ..Default::default()
            },
        )
        .await
        .unwrap();
        assert!(!saved.accept_shares);
    }

    #[tokio::test]
    async fn turning_seasonal_mixes_off_deletes_seasonal_playlists_and_keeps_moment_playlists() {
        let db = test_db::migrated().await;
        folder_of(&db, "alice").await;
        let alice = test_ctx("alice");

        // Defaults to enabled so existing users keep current behavior.
        assert!(get_in(&db, &alice).await.unwrap().discovery_seasonal_enabled);

        // Seed a Seasonal mix, an orphaned retired seasonal mix (`diwali`), and a Moment mix.
        ContextualMixStateRow::upsert_playlist_id_in(
            &db,
            "alice",
            "winter_holiday",
            Some("pl-seasonal-1"),
            Some("2027-01-05"),
        )
        .await
        .unwrap();
        ContextualMixStateRow::upsert_playlist_id_in(
            &db,
            "alice",
            "diwali",
            Some("pl-retired-1"),
            Some("2026-11-10"),
        )
        .await
        .unwrap();
        ContextualMixStateRow::upsert_playlist_id_in(
            &db,
            "alice",
            "drive",
            Some("pl-moment-1"),
            None,
        )
        .await
        .unwrap();

        let navi = NavidromeStub::start();
        let of = NavidromeFor(Ok(navi.client()));

        let saved = update_in(
            &db,
            &of,
            None,
            &alice,
            UpdateUserSettings {
                discovery_seasonal_enabled: Some(false),
                ..Default::default()
            },
        )
        .await
        .unwrap();
        assert!(!saved.discovery_seasonal_enabled);

        let mut asked = navi.asked();
        asked.sort();
        assert_eq!(
            asked,
            [
                "/api/playlist/pl-retired-1",
                "/api/playlist/pl-seasonal-1",
                "/auth/login"
            ]
        );

        let seasonal_state = ContextualMixStateRow::get_in(&db, "alice", "winter_holiday")
            .await
            .unwrap()
            .unwrap();
        assert_eq!(seasonal_state.navidrome_playlist_id, None);
        assert!(ContextualMixStateRow::get_in(&db, "alice", "diwali")
            .await
            .unwrap()
            .is_none());

        // Moment mix playlist must remain completely untouched.
        let moment_state = ContextualMixStateRow::get_in(&db, "alice", "drive")
            .await
            .unwrap()
            .unwrap();
        assert_eq!(
            moment_state.navidrome_playlist_id.as_deref(),
            Some("pl-moment-1")
        );
    }

    #[tokio::test]
    async fn stale_off_cleanup_does_not_delete_seasonal_playlist_after_reenable() {
        let db = test_db::migrated().await;
        folder_of(&db, "alice").await;
        let alice = test_ctx("alice");

        // DB currently has discovery_seasonal_enabled = true (a newer ON request already committed).
        let old = UserSettings::upsert_in(
            &db,
            "alice",
            UpdateUserSettings {
                discovery_seasonal_enabled: Some(true),
                ..Default::default()
            },
        )
        .await
        .unwrap();
        ContextualMixStateRow::upsert_playlist_id_in(
            &db,
            "alice",
            "winter_holiday",
            Some("pl-active-1"),
            Some("2027-01-05"),
        )
        .await
        .unwrap();

        // An older OFF request finally acquires the lock after ON committed.
        let stale_off = UpdateUserSettings {
            discovery_seasonal_enabled: Some(false),
            ..Default::default()
        };
        let navi = NavidromeStub::start();
        let of = NavidromeFor(Ok(navi.client()));
        cleanup_stale_discovery_playlists(&db, &of, None, &alice, &old, &stale_off).await;

        assert!(
            navi.asked().is_empty(),
            "stale OFF cleanup must not touch Navidrome once DB is re-enabled"
        );
        let state = ContextualMixStateRow::get_in(&db, "alice", "winter_holiday")
            .await
            .unwrap()
            .unwrap();
        assert_eq!(state.navidrome_playlist_id.as_deref(), Some("pl-active-1"));
    }

    #[test]
    fn endless_settings_validation_normalizes_feel_and_enforces_bounds() {
        let ok = checked(UpdateUserSettings {
            endless_feel: Some("  Tight ".into()),
            endless_batch_size: Some(20),
            endless_trigger_remaining: Some(1),
            ..Default::default()
        })
        .unwrap();
        assert_eq!(ok.endless_feel.as_deref(), Some("tight"));

        let bad_feel = checked(UpdateUserSettings {
            endless_feel: Some("chaotic".into()),
            ..Default::default()
        })
        .unwrap_err();
        assert_eq!(bad_feel.setting, Some(Setting::EndlessFeel));

        for invalid_batch in [0, 21] {
            let err = checked(UpdateUserSettings {
                endless_batch_size: Some(invalid_batch),
                ..Default::default()
            })
            .unwrap_err();
            assert_eq!(err.setting, Some(Setting::EndlessBatchSize));
        }

        for invalid_trigger in [0, 11] {
            let err = checked(UpdateUserSettings {
                endless_trigger_remaining: Some(invalid_trigger),
                ..Default::default()
            })
            .unwrap_err();
            assert_eq!(err.setting, Some(Setting::EndlessTriggerRemaining));
        }
    }

    #[tokio::test]
    async fn listenbrainz_publish_feedback_requires_token_and_clears_when_token_removed() {
        let db = test_db::migrated().await;
        folder_of(&db, "alice").await;
        let alice = test_ctx("alice");
        let navi = NavidromeStub::start();
        let of = NavidromeFor(Ok(navi.client()));

        // Enabling without a token is refused.
        let err = update_in(
            &db,
            &of,
            None,
            &alice,
            UpdateUserSettings {
                listenbrainz_publish_feedback: Some(true),
                ..Default::default()
            },
        )
        .await
        .unwrap_err();
        assert_eq!(err.setting, Some(Setting::ListenBrainzPublishFeedback));

        // Providing token + enabling in the same update succeeds.
        let saved = update_in(
            &db,
            &of,
            None,
            &alice,
            UpdateUserSettings {
                listenbrainz_token: Some("lb-token-123".into()),
                listenbrainz_publish_feedback: Some(true),
                ..Default::default()
            },
        )
        .await
        .unwrap();
        assert!(saved.listenbrainz_publish_feedback);

        // Clearing the token automatically disables feedback publishing.
        let cleared = update_in(
            &db,
            &of,
            None,
            &alice,
            UpdateUserSettings {
                listenbrainz_token: Some("   ".into()),
                ..Default::default()
            },
        )
        .await
        .unwrap();
        assert!(!cleared.listenbrainz_publish_feedback);
    }

    #[tokio::test]
    async fn a_name_only_save_renames_only_the_changed_playlist_and_notifies_listeners() {
        let db = test_db::migrated().await;
        let user = test_ctx("playlist-rename");
        folder_of(&db, &user.user_id).await;
        UserSettings::upsert_in(
            &db,
            &user.user_id,
            UpdateUserSettings {
                discovery_enabled: Some(true),
                ..Default::default()
            },
        )
        .await
        .unwrap();
        let ids = format!(r#"{{"Balanced":"{ADVENT}","Adventurous":"unchanged"}}"#);
        sqlx::query("UPDATE user_settings SET discovery_navidrome_playlist_id = ?")
            .bind(&ids)
            .execute(&db)
            .await
            .unwrap();
        let navi = NavidromeStub::start();
        let of = NavidromeFor(Ok(navi.client()));
        let before = crate::events::current_revisions(&user.id());
        let rename = UpdateUserSettings {
            discovery_playlist_name: Some(
                r#"{"Conservative":"Comfort Zone","Balanced":"Sunday Songs","Adventurous":"Deep Cuts"}"#.into(),
            ),
            ..Default::default()
        };
        let saved = update_in_detailed(&db, &of, None, &user, rename.clone())
            .await
            .unwrap();

        assert!(saved.empty_profiles_to_generate.is_empty());
        assert_eq!(saved.settings.discovery_navidrome_playlist_id, Some(ids));
        let path = format!("/api/playlist/{ADVENT}");
        assert_eq!(navi.asked(), ["/auth/login", path.as_str()]);
        assert_eq!(navi.posted(&path), [r#"{"name":"Sunday Songs"}"#]);
        let after = crate::events::current_revisions(&user.id());
        assert!(after.playlists > before.playlists);
        assert!(after.discovery > before.discovery);

        update_in_detailed(&db, &of, None, &user, rename)
            .await
            .unwrap();
        assert_eq!(navi.asked(), ["/auth/login", path.as_str()]);
    }

    #[tokio::test]
    async fn reenabling_rolling_profile_with_pending_tracks_reconciles_playlist_immediately() {
        let db = test_db::migrated().await;
        let folder_id = folder_of(&db, "alice").await;
        let alice = test_ctx("alice");

        // Start with Discovery enabled on Conservative + Balanced, and Balanced has a pending track.
        UserSettings::upsert_in(
            &db,
            "alice",
            UpdateUserSettings {
                discovery_enabled: Some(true),
                discovery_profiles: Some("Conservative,Balanced".into()),
                ..Default::default()
            },
        )
        .await
        .unwrap();
        sqlx::query("UPDATE user_settings SET discovery_navidrome_playlist_id = ?")
            .bind(format!(r#"{{"Balanced":"{ADVENT}"}}"#))
            .execute(&db)
            .await
            .unwrap();
        sqlx::query(
            "INSERT INTO discovery_tracks \
                (id, song_id, title, artist, album, path, folder_id, profile, status, pack_slug) \
             VALUES ('dt-bal-1', 'nd-bal-1', 'Kept Gem', 'Indie Act', 'LP', \
                     '/music/alice/Discovery/Balanced/01.flac', ?, 'Balanced', 'Pending', NULL)",
        )
        .bind(&folder_id)
        .execute(&db)
        .await
        .unwrap();

        // 1. Disable Balanced -> deletes its Navidrome smart playlist and clears its stored ID.
        let navi_off = NavidromeStub::start();
        let of_off = NavidromeFor(Ok(navi_off.client()));
        let off_outcome = update_in_detailed(
            &db,
            &of_off,
            Some(Path::new("/music")),
            &alice,
            UpdateUserSettings {
                discovery_profiles: Some("Conservative".into()),
                ..Default::default()
            },
        )
        .await
        .unwrap();
        assert!(off_outcome.empty_profiles_to_generate.is_empty());
        assert_eq!(
            off_outcome.settings.discovery_navidrome_playlist_id,
            None
        );
        assert_eq!(
            navi_off.asked(),
            ["/auth/login", format!("/api/playlist/{ADVENT}").as_str()]
        );

        // 2. Re-enable Balanced -> immediately recreates its Navidrome smart playlist and does NOT
        //    queue Balanced as empty for targeted generation.
        let navi_on = NavidromeStub::start();
        let created = native_playlist("pl-bal-restored", "Fresh Picks", 1, false, Some(DISCOVERY_RULES));
        navi_on.answer("/api/playlist", &[&created]);
        let of_on = NavidromeFor(Ok(navi_on.client()));
        let on_outcome = update_in_detailed(
            &db,
            &of_on,
            Some(Path::new("/music")),
            &alice,
            UpdateUserSettings {
                discovery_profiles: Some("Conservative,Balanced".into()),
                ..Default::default()
            },
        )
        .await
        .unwrap();
        assert!(
            on_outcome.empty_profiles_to_generate.is_empty(),
            "profile with existing pending rolling tracks must not be queued as empty"
        );
        assert_eq!(
            UserSettings::get_playlist_id_for_profile(
                &on_outcome.settings.discovery_navidrome_playlist_id,
                "Balanced",
            )
            .as_deref(),
            Some("pl-bal-restored")
        );
        assert_eq!(navi_on.asked(), ["/auth/login", "/api/playlist"]);
    }

    #[tokio::test]
    async fn enabling_empty_profiles_or_flipping_discovery_on_identifies_empty_profiles_for_generation()
    {
        let db = test_db::migrated().await;
        let folder_id = folder_of(&db, "alice").await;
        let alice = test_ctx("alice");

        // Seed one rolling pending track for Balanced and one seasonal track (must not count as
        // a rolling track for Adventurous).
        sqlx::query(
            "INSERT INTO discovery_tracks \
                (id, song_id, title, artist, album, path, folder_id, profile, status, pack_slug) \
             VALUES ('dt-bal-1', 'nd-bal-1', 'Balanced Gem', 'Artist A', 'LP', \
                     '/music/alice/Discovery/Balanced/01.flac', ?, 'Balanced', 'Pending', NULL), \
                    ('dt-seas-1', 'nd-seas-1', 'Seasonal Song', 'Artist B', 'EP', \
                     '/music/alice/Discovery/Seasonal/winter_holiday/01.flac', ?, 'Adventurous', 'Pending', 'winter_holiday')",
        )
        .bind(&folder_id)
        .bind(&folder_id)
        .execute(&db)
        .await
        .unwrap();

        // Start with discovery_enabled = false and profiles = Balanced,Adventurous.
        UserSettings::upsert_in(
            &db,
            "alice",
            UpdateUserSettings {
                discovery_enabled: Some(false),
                discovery_profiles: Some("Balanced,Adventurous".into()),
                ..Default::default()
            },
        )
        .await
        .unwrap();

        // 1. Flip discovery_enabled false -> true: Balanced has pending tracks (reconciles now),
        //    Adventurous has 0 rolling tracks (queued for targeted generation, NOT reconciled as 0-track).
        let navi = NavidromeStub::start();
        let created = native_playlist("pl-bal-on", "Fresh Picks", 1, false, Some(DISCOVERY_RULES));
        navi.answer("/api/playlist", &[&created]);
        let of = NavidromeFor(Ok(navi.client()));
        let flip_outcome = update_in_detailed(
            &db,
            &of,
            Some(Path::new("/music")),
            &alice,
            UpdateUserSettings {
                discovery_enabled: Some(true),
                ..Default::default()
            },
        )
        .await
        .unwrap();
        assert_eq!(
            flip_outcome.empty_profiles_to_generate,
            vec![DiscoveryProfile::Adventurous]
        );
        assert_eq!(
            UserSettings::get_playlist_id_for_profile(
                &flip_outcome.settings.discovery_navidrome_playlist_id,
                "Balanced",
            )
            .as_deref(),
            Some("pl-bal-on")
        );
        assert_eq!(
            UserSettings::get_playlist_id_for_profile(
                &flip_outcome.settings.discovery_navidrome_playlist_id,
                "Adventurous",
            ),
            None,
            "empty newly enabled profile must not create a 0-track playlist while preparing"
        );

        // 2. While discovery_enabled is already true, adding Conservative (empty) returns only Conservative.
        let add_outcome = update_in_detailed(
            &db,
            &NOT_LINKED,
            Some(Path::new("/music")),
            &alice,
            UpdateUserSettings {
                discovery_profiles: Some("Conservative,Balanced,Adventurous".into()),
                ..Default::default()
            },
        )
        .await
        .unwrap();
        assert_eq!(
            add_outcome.empty_profiles_to_generate,
            vec![DiscoveryProfile::Conservative]
        );
    }

    #[tokio::test]
    async fn disabling_discovery_or_profile_prunes_pending_generation_queue() {
        use crate::server_fns::discovery::{
            pending_generation_profiles_for, queue_pending_generation_profiles,
        };

        let db = test_db::migrated().await;
        let uid = format!("test-settings-prune-{}", uuid::Uuid::new_v4());
        folder_of(&db, &uid).await;
        let ctx = test_ctx(&uid);

        UserSettings::upsert_in(
            &db,
            &uid,
            UpdateUserSettings {
                discovery_enabled: Some(true),
                discovery_profiles: Some("Conservative,Balanced,Adventurous".into()),
                ..Default::default()
            },
        )
        .await
        .unwrap();

        queue_pending_generation_profiles(
            &uid,
            vec![DiscoveryProfile::Conservative, DiscoveryProfile::Adventurous],
        );

        // Removing Adventurous prunes it from the pending generation queue while keeping Conservative.
        update_in_detailed(
            &db,
            &NOT_LINKED,
            None,
            &ctx,
            UpdateUserSettings {
                discovery_profiles: Some("Conservative,Balanced".into()),
                ..Default::default()
            },
        )
        .await
        .unwrap();
        assert_eq!(
            pending_generation_profiles_for(&uid),
            vec![DiscoveryProfile::Conservative]
        );

        // Turning discovery off clears all queued profiles for the user.
        update_in_detailed(
            &db,
            &NOT_LINKED,
            None,
            &ctx,
            UpdateUserSettings {
                discovery_enabled: Some(false),
                ..Default::default()
            },
        )
        .await
        .unwrap();
        assert!(pending_generation_profiles_for(&uid).is_empty());
    }

    #[tokio::test]
    async fn listenbrainz_username_and_token_are_trimmed_on_save() {
        let db = test_db::migrated().await;
        let uid = format!("test-settings-lb-trim-{}", uuid::Uuid::new_v4());
        folder_of(&db, &uid).await;
        let ctx = test_ctx(&uid);

        let saved = update_in(
            &db,
            &NOT_LINKED,
            None,
            &ctx,
            UpdateUserSettings {
                listenbrainz_username: Some("  alice_lb  ".into()),
                listenbrainz_token: Some("\t secret-token \n".into()),
                ..Default::default()
            },
        )
        .await
        .unwrap();

        assert_eq!(saved.listenbrainz_username.as_deref(), Some("alice_lb"));
        assert_eq!(saved.listenbrainz_token.as_deref(), Some("secret-token"));
    }
}
