//! A user's settings.

use crate::auth::UserCtx;
use crate::core::database_failure;
use crate::core::index::{NavidromeOf, ServerNavidrome};
use crate::core::playlists::{discovery_key, lock};
use crate::models::discovery_playlist::DiscoveryTrackRow;
use crate::models::folder::Folder;
use crate::models::user_settings::{
    PlaylistRepair, UpdateUserSettings, UserSettings, ENDLESS_BATCH_SIZES, ENDLESS_FEELS,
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

fn stale_settings(locale: Option<&str>) -> Failure {
    use soulbeet_i18n::{Locale, Translator};
    let locale = locale.and_then(Locale::from_bcp47).unwrap_or(Locale::En);
    refused(Translator(locale).settings_save_conflict().into())
}

#[cfg(test)]
fn checked(update: UpdateUserSettings) -> Result<UpdateUserSettings, NotSaved> {
    checked_against(update, &UserSettings::default())
}

fn checked_against(
    mut update: UpdateUserSettings,
    old: &UserSettings,
) -> Result<UpdateUserSettings, NotSaved> {
    let history = update.scrobble_discovery_previews.is_some();
    let user = update.expected_user_id.take();
    let generation = update.expected_scrobble_discovery_generation.take();
    if ((history || update.lrclib_word_timing.is_some()) && user.is_none())
        || (history && generation.is_none())
        || user.is_some_and(|id| id != old.user_id)
        || generation.is_some_and(|g| g != old.scrobble_discovery_generation)
        || update
            .expected_endless_enabled
            .take()
            .is_some_and(|v| v != old.endless_enabled)
        || update
            .expected_endless_feel
            .take()
            .is_some_and(|v| v != old.endless_feel)
        || update
            .expected_endless_batch_size
            .take()
            .is_some_and(|v| v != old.endless_batch_size)
        || update
            .expected_endless_trigger_remaining
            .take()
            .is_some_and(|v| v != old.endless_trigger_remaining)
        || update
            .expected_endless_include_discovery
            .take()
            .is_some_and(|v| v != old.endless_include_discovery)
        || update
            .expected_discovery_profiles
            .take()
            .is_some_and(|v| v != old.discovery_profiles)
    {
        return Err(NotSaved {
            failure: stale_settings(old.locale.as_deref()),
            setting: None,
        });
    }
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
    for (field, proposed, expected, current) in [
        (
            Setting::DiscoveryTrackCounts,
            &mut update.discovery_track_count,
            update.expected_discovery_track_count.take(),
            &old.discovery_track_count,
        ),
        (
            Setting::DiscoveryLifetimes,
            &mut update.discovery_lifetime_days,
            update.expected_discovery_lifetime_days.take(),
            &old.discovery_lifetime_days,
        ),
        (
            Setting::DiscoveryPlaylistNames,
            &mut update.discovery_playlist_name,
            update.expected_discovery_playlist_name.take(),
            &old.discovery_playlist_name,
        ),
    ] {
        if let Some(raw) = proposed {
            *proposed = merge_mix_values(
                field,
                raw,
                expected.as_deref(),
                current,
                old.locale.as_deref(),
            )
            .map_err(NotSaved::of(field))?;
        }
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

/// Compare effective values, including old integer totals. Only validate and replace edited keys.
fn merge_mix_values(
    field: Setting,
    proposed: &str,
    expected: Option<&str>,
    current: &str,
    locale: Option<&str>,
) -> Result<Option<String>, Failure> {
    let what = match field {
        Setting::DiscoveryTrackCounts => "track counts",
        Setting::DiscoveryLifetimes => "lifetimes",
        Setting::DiscoveryPlaylistNames => "playlist names",
        _ => unreachable!(),
    };
    let invalid = || {
        refused(format!(
            "Discovery {what} are not an object of profile to value"
        ))
    };
    let Ok(Value::Object(map)) = serde_json::from_str::<Value>(proposed) else {
        return Err(invalid());
    };
    if let Some(profile) = map
        .keys()
        .find(|k| !DiscoveryProfile::NAMES.contains(&k.as_str()))
    {
        return Err(unknown_profile(profile));
    }
    let expanded = |raw: &str| match field {
        Setting::DiscoveryTrackCounts => serde_json::json!(UserSettings::track_counts(raw)),
        Setting::DiscoveryLifetimes => serde_json::json!(UserSettings::lifetime_days(raw)),
        _ => Value::Object(
            DiscoveryProfile::NAMES
                .into_iter()
                .map(|key| {
                    (
                        key.to_owned(),
                        Value::from(UserSettings::get_playlist_name_for_profile(raw, key)),
                    )
                })
                .collect(),
        ),
    };
    let live = expanded(current);
    let base = expected.map(expanded).unwrap_or_else(|| live.clone());
    // Leave missing, unknown or invalid keys alone when editing a different mix.
    let mut stored = serde_json::from_str::<Value>(current)
        .ok()
        .filter(Value::is_object)
        .unwrap_or_else(|| live.clone());
    let mut changed = false;
    for key in DiscoveryProfile::NAMES {
        let Some(value) = map.get(key) else {
            return Err(refused(format!(
                "Discovery {what} must name Conservative, Balanced and Adventurous"
            )));
        };
        if *value == base[key] || *value == live[key] {
            continue;
        }
        let desired = match field {
            Setting::DiscoveryPlaylistNames => {
                let name = value.as_str().ok_or_else(invalid)?.trim();
                if name.is_empty() {
                    return Err(refused(format!(
                        "The discovery playlist name for {key} is empty"
                    )));
                }
                if name.chars().count() > PLAYLIST_NAME_MAX_CHARS {
                    return Err(refused(format!("The discovery playlist name for {key} is longer than {PLAYLIST_NAME_MAX_CHARS} characters")));
                }
                Value::from(name)
            }
            _ => {
                let n = value.as_i64().ok_or_else(invalid)?;
                let (bounds, label, unit) = if field == Setting::DiscoveryTrackCounts {
                    (TRACK_COUNTS, "track count", "")
                } else {
                    (LIFETIME_DAYS, "lifetime", " days")
                };
                if !bounds.contains(&n) {
                    let (min, max) = (bounds.start(), bounds.end());
                    return Err(refused(format!(
                        "Discovery {label} for {key} must be {min} to {max}{unit}, not {n}"
                    )));
                }
                Value::from(n)
            }
        };
        if desired != live[key] && desired != base[key] {
            if live[key] != base[key] {
                return Err(stale_settings(locale));
            }
            stored[key] = desired;
            changed = true;
        }
    }
    Ok(changed.then(|| stored.to_string()))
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
    let database = |e| NotSaved {
        failure: database_failure(Stage::Input, e),
        setting: None,
    };
    // Read preconditions under the same writer lock as the sparse save.
    let mut tx = db
        .begin_with("BEGIN IMMEDIATE")
        .await
        .map_err(|e| database(e.to_string()))?;
    let old = UserSettings::read(&mut *tx, &ctx.user_id)
        .await
        .map_err(database)?;
    let mut update = checked_against(update, &old)?;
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
    if !update.retain_changes(&old) {
        tx.commit().await.map_err(|e| database(e.to_string()))?;
        return Ok(UpdateOutcome {
            settings: old,
            empty_profiles_to_generate: Vec::new(),
        });
    }
    UserSettings::write(&mut tx, &ctx.user_id, update.clone(), None)
        .await
        .map_err(database)?;
    let mut saved = UserSettings::read(&mut *tx, &ctx.user_id)
        .await
        .map_err(database)?;
    tx.commit().await.map_err(|e| database(e.to_string()))?;

    let (empty_profiles_to_generate, repairs) =
        cleanup_stale_discovery_playlists(db, navidrome, music_path, ctx, &old, &update).await;
    if update.discovery_profiles.is_some() || update.discovery_enabled.is_some() {
        if let Ok(current) = UserSettings::get_in(db, &ctx.user_id).await {
            saved.discovery_navidrome_playlist_id = current.discovery_navidrome_playlist_id;
        }
    }
    saved.playlist_repairs = repairs;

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
    let resource = settings_resource(update);
    crate::events::notify_user(&ctx.id(), domains, None, resource);

    Ok(UpdateOutcome {
        settings: saved,
        empty_profiles_to_generate,
    })
}

fn settings_resource(mut update: UpdateUserSettings) -> Option<String> {
    let resource = match (
        update.scrobble_discovery_previews.take(),
        update.lrclib_word_timing.take(),
    ) {
        (Some(_), None) => "scrobble_discovery_previews",
        (None, Some(_)) => "lrclib_word_timing",
        _ => return None,
    };
    (update == UpdateUserSettings::default()).then(|| resource.to_owned())
}

async fn cleanup_stale_discovery_playlists(
    db: &SqlitePool,
    navidrome: &dyn NavidromeOf,
    music_path: Option<&Path>,
    ctx: &UserCtx,
    old: &UserSettings,
    update: &UpdateUserSettings,
) -> (Vec<DiscoveryProfile>, Vec<PlaylistRepair>) {
    if update.discovery_enabled.is_none()
        && update.discovery_profiles.is_none()
        && update.discovery_playlist_name.is_none()
        && update.discovery_seasonal_enabled.is_none()
    {
        return Default::default();
    }
    let _guard = lock(&discovery_key(&ctx.user_id)).await;
    let Ok(current) = UserSettings::get_in(db, &ctx.user_id).await else {
        return Default::default();
    };
    reconcile_changes(
        db,
        navidrome,
        music_path,
        ctx,
        &current,
        PlaylistChange::Save(old, update),
    )
    .await
}

pub(crate) async fn retry_playlists(
    ctx: &UserCtx,
    expected_user_id: String,
    repairs: Vec<PlaylistRepair>,
) -> Result<Vec<PlaylistRepair>, Failure> {
    if expected_user_id != ctx.user_id || repairs.len() > 3 * DiscoveryProfile::ALL.len() + 2 {
        return Err(stale_settings(None));
    }
    let db = &crate::db::DB;
    let _guard = lock(&discovery_key(&ctx.user_id)).await;
    let current = get_in(db, ctx).await?;
    let (_, failed) = reconcile_changes(
        db,
        &ServerNavidrome,
        crate::config::CONFIG.navidrome_music_path(),
        ctx,
        &current,
        PlaylistChange::Retry(&repairs),
    )
    .await;
    Ok(failed)
}

enum PlaylistChange<'a> {
    Save(&'a UserSettings, &'a UpdateUserSettings),
    Retry(&'a [PlaylistRepair]),
}

/// Under the listener's lock, resolve every target from the current settings and stored IDs.
async fn reconcile_changes(
    db: &SqlitePool,
    navidrome: &dyn NavidromeOf,
    music_path: Option<&Path>,
    ctx: &UserCtx,
    current: &UserSettings,
    change: PlaylistChange<'_>,
) -> (Vec<DiscoveryProfile>, Vec<PlaylistRepair>) {
    use crate::core::discovery::parse_profiles;
    use PlaylistRepair::*;

    let user_id = &ctx.user_id;
    let enabled = parse_profiles(&current.discovery_profiles);
    let (old, update, retry) = match change {
        PlaylistChange::Save(old, update) => (old, Some(update), &[][..]),
        PlaylistChange::Retry(actions) => (current, None, actions),
    };
    let profiles_changed = update.is_some_and(|u| {
        u.discovery_enabled == Some(current.discovery_enabled)
            || u.discovery_profiles.as_ref() == Some(&current.discovery_profiles)
    });
    let seasonal_changed = update
        .is_some_and(|u| u.discovery_seasonal_enabled == Some(current.discovery_seasonal_enabled));
    let names = update.and_then(|u| u.discovery_playlist_name.as_deref());
    if profiles_changed {
        crate::server_fns::discovery::prune_pending_generation_profiles(
            user_id,
            current.discovery_enabled,
            &enabled,
        );
    }

    let ids: std::collections::HashMap<String, String> = current
        .discovery_navidrome_playlist_id
        .as_deref()
        .and_then(|s| serde_json::from_str(s).ok())
        .unwrap_or_default();
    let mut failed = Vec::new();
    let mut actions = Vec::new();
    let mut empty = Vec::new();
    let old_enabled = parse_profiles(&old.discovery_profiles);
    let mut folder = None;
    for profile in DiscoveryProfile::ALL {
        let key = profile.name();
        let active = current.discovery_enabled && enabled.contains(&profile);
        let remove = Remove(key.into());
        let was_active = old.discovery_enabled && old_enabled.contains(&profile);
        if !active {
            let removed = profiles_changed && (was_active || !current.discovery_enabled);
            if ids.contains_key(key) && (removed || retry.contains(&remove)) {
                actions.push(remove);
            }
            continue;
        }
        let restore = Restore(key.into());
        let activated = profiles_changed && !was_active;
        if activated || retry.contains(&restore) {
            if folder.is_none() {
                match Folder::get_for_user_in(db, user_id).await {
                    Ok(found) => folder = found,
                    Err(_) => {
                        failed.push(restore);
                        continue;
                    }
                }
            }
            if let Some(folder) = &folder {
                match DiscoveryTrackRow::get_pending_by_folder_and_profile_in(db, &folder.id, key)
                    .await
                {
                    Ok(rows) if !rows.is_empty() => {
                        actions.push(restore);
                        continue;
                    }
                    Ok(_) if activated => empty.push(profile),
                    Err(_) => {
                        failed.push(restore);
                        continue;
                    }
                    _ => {}
                }
            }
        }
        let rename = Rename(key.into());
        let renamed = names.is_some_and(|updated| {
            let wanted = UserSettings::get_playlist_name_for_profile(updated, key);
            wanted != UserSettings::get_playlist_name_for_profile(&old.discovery_playlist_name, key)
                && wanted
                    == UserSettings::get_playlist_name_for_profile(
                        &current.discovery_playlist_name,
                        key,
                    )
        });
        if ids.contains_key(key) && (renamed || retry.contains(&rename)) {
            actions.push(rename);
        }
    }

    if !current.discovery_seasonal_enabled && (seasonal_changed || retry.contains(&RemoveSeasonal))
    {
        match crate::core::contextual::has_stored_seasonal_playlist_ids_in(db, user_id).await {
            Ok(true) => actions.push(RemoveSeasonal),
            Ok(false) => {}
            Err(_) => failed.push(RemoveSeasonal),
        }
    }
    if current.discovery_seasonal_enabled && (seasonal_changed || retry.contains(&RestoreSeasonal))
    {
        match (
            DiscoveryTrackRow::pending_for_user_in(db, user_id).await,
            crate::core::discovery::kept_this_season_in(db, user_id, chrono::Utc::now()).await,
        ) {
            (Ok(rows), Ok(kept)) => {
                if !kept.is_empty() || rows.iter().any(|t| t.pack_slug.is_some()) {
                    actions.push(RestoreSeasonal);
                }
            }
            _ => failed.push(RestoreSeasonal),
        }
    }
    if actions.is_empty() {
        return (empty, failed);
    }
    let Ok(navi) = navidrome.navidrome_of(&ctx.id()).await else {
        failed.extend(actions);
        return (empty, failed);
    };

    let needs_place = actions
        .iter()
        .any(|action| matches!(action, Restore(_) | RestoreSeasonal));
    let place = if needs_place {
        if folder.is_none() {
            folder = Folder::get_for_user_in(db, user_id).await.ok().flatten();
        }
        match folder {
            Some(folder) => {
                crate::core::discovery::discovery_place_in(db, &navi, music_path, &folder)
                    .await
                    .ok()
                    .flatten()
            }
            None => None,
        }
    } else {
        None
    };

    let mut removed = Vec::new();
    for action in actions {
        if update.is_none() {
            if let Rename(key) | Remove(key) = &action {
                match navi.get_native_playlist(&ids[key]).await {
                    Ok(Some(playlist))
                        if playlist.is_smart()
                            && playlist.owner_name.eq_ignore_ascii_case(navi.username()) =>
                    {
                        if matches!(&action, Rename(_))
                            && playlist.name
                                == UserSettings::get_playlist_name_for_profile(
                                    &current.discovery_playlist_name,
                                    key,
                                )
                        {
                            continue;
                        }
                    }
                    Ok(None) if matches!(&action, Remove(_)) => {
                        removed.push(key.clone());
                        continue;
                    }
                    _ => {
                        failed.push(action);
                        continue;
                    }
                }
            }
        }
        let done = match &action {
            Rename(key) => {
                let name = UserSettings::get_playlist_name_for_profile(
                    &current.discovery_playlist_name,
                    key,
                );
                let change = soulbeet::navidrome::SmartPlaylistChange {
                    name: Some(&name),
                    rules: None,
                };
                navi.update_smart_playlist(&ids[key], &change).await.is_ok()
            }
            Remove(key) => {
                let id = &ids[key];
                // Some servers reject deletion of an already missing playlist.
                let gone = navi.delete_smart_playlist(id).await.is_ok()
                    || matches!(navi.get_native_playlist(id).await, Ok(None));
                if gone {
                    removed.push(key.clone());
                }
                gone
            }
            Restore(key) => match (&place, key.parse()) {
                (Some(place), Ok(profile)) => {
                    crate::server_fns::discovery::reconcile_rolling_profiles_unlocked(
                        db,
                        &navi,
                        user_id,
                        current,
                        place,
                        &[profile],
                    )
                    .await
                    .is_ok()
                }
                _ => false,
            },
            RemoveSeasonal => crate::core::contextual::cleanup_stale_seasonal_playlists_in(
                db,
                &navi,
                user_id,
                chrono::Utc::now(),
            )
            .await
            .is_ok(),
            RestoreSeasonal => match &place {
                Some(place) => crate::core::contextual::reconcile_seasonal_playlists_in(
                    db,
                    &navi,
                    user_id,
                    place,
                    chrono::Utc::now(),
                )
                .await
                .is_ok(),
                None => false,
            },
        };
        if !done {
            failed.push(action);
        }
    }
    if !removed.is_empty() {
        // Keep IDs stored by other successful actions in this same save.
        let mut query = sqlx::QueryBuilder::<sqlx::Sqlite>::new(
            "UPDATE user_settings SET discovery_navidrome_playlist_id = NULLIF(json_remove(discovery_navidrome_playlist_id",
        );
        for key in &removed {
            query.push(", ").push_bind(format!("$.{key}"));
        }
        query.push("), '{}') WHERE user_id = ").push_bind(user_id);
        if query.build().execute(db).await.is_err() {
            failed.extend(removed.into_iter().map(Remove));
        }
    }
    if !failed.is_empty() {
        tracing::warn!(
            count = failed.len(),
            "Could not update all managed Discovery playlists"
        );
    }
    (empty, failed)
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

    #[tokio::test]
    async fn concurrent_history_updates_require_user_and_generation_and_notify_only_settings() {
        use shared::{download::DownloadEvent, events::StateDomain};

        let dir = tempfile::tempdir().unwrap();
        let db = test_db::migrated_file(dir.path()).await;
        let ctx = test_ctx("history-race");
        folder_of(&db, &ctx.user_id).await;
        let mut events = crate::globals::get_or_create_user_channel(&ctx.id())
            .await
            .subscribe();
        let update = UpdateUserSettings {
            expected_user_id: Some(ctx.user_id.clone()),
            expected_scrobble_discovery_generation: Some(0),
            scrobble_discovery_previews: Some(true),
            discovery_seasonal_enabled: Some(true),
            ..Default::default()
        };
        for edit in [
            UpdateUserSettings {
                expected_user_id: None,
                ..update.clone()
            },
            UpdateUserSettings {
                expected_scrobble_discovery_generation: None,
                ..update.clone()
            },
            UpdateUserSettings {
                expected_user_id: Some("other".into()),
                ..update.clone()
            },
            UpdateUserSettings {
                expected_user_id: Some("other".into()),
                accept_shares: Some(false),
                ..Default::default()
            },
        ] {
            assert!(update_in(&db, &NOT_LINKED, None, &ctx, edit).await.is_err());
        }
        let (a, b) = tokio::join!(
            update_in(&db, &NOT_LINKED, None, &ctx, update.clone()),
            update_in(&db, &NOT_LINKED, None, &ctx, update),
        );
        assert_ne!(a.is_ok(), b.is_ok());
        let saved = a.or(b).unwrap();
        assert!(saved.scrobble_discovery_previews && saved.accept_shares);
        assert_eq!(saved.scrobble_discovery_generation, 1);
        let mut observed = Vec::new();
        while let Ok(event) = events.try_recv() {
            if let DownloadEvent::DomainChanged {
                domain,
                resource_id,
                ..
            } = event
            {
                observed.push((domain, resource_id));
            }
        }
        assert_eq!(
            observed,
            [(
                StateDomain::Settings,
                Some("scrobble_discovery_previews".to_owned())
            )]
        );
    }

    #[tokio::test]
    async fn only_word_timing_edits_identify_the_lyrics_setting() {
        use shared::{download::DownloadEvent, events::StateDomain};

        let db = test_db::migrated().await;
        let ctx = test_ctx("lyrics-events");
        folder_of(&db, &ctx.user_id).await;
        let mut events = crate::globals::get_or_create_user_channel(&ctx.id())
            .await
            .subscribe();
        for (enabled, shares, history, resource) in [
            (true, Some(true), None, Some("lrclib_word_timing")),
            (false, None, None, Some("lrclib_word_timing")),
            (true, Some(false), None, None),
            (false, None, Some(true), None),
        ] {
            let edit = UpdateUserSettings {
                expected_user_id: Some(ctx.user_id.clone()),
                lrclib_word_timing: Some(enabled),
                accept_shares: shares,
                expected_scrobble_discovery_generation: history.map(|_| 0),
                scrobble_discovery_previews: history,
                ..Default::default()
            };
            update_in(&db, &NOT_LINKED, None, &ctx, edit).await.unwrap();
            let event = tokio::time::timeout(std::time::Duration::from_secs(2), events.recv())
                .await
                .unwrap()
                .unwrap();
            let DownloadEvent::DomainChanged {
                domain,
                resource_id,
                ..
            } = event
            else {
                panic!("expected a settings change");
            };
            assert_eq!(domain, StateDomain::Settings);
            assert_eq!(resource_id.as_deref(), resource);
            assert!(events.is_empty());
        }
    }

    #[tokio::test]
    async fn unchanged_settings_do_not_write_or_start_work() {
        let db = test_db::migrated().await;
        let ctx = test_ctx("unchanged");
        folder_of(&db, &ctx.user_id).await;
        let navi = NavidromeStub::start();
        let of = NavidromeFor(Ok(navi.client()));
        let edit = UpdateUserSettings {
            expected_user_id: Some(ctx.user_id.clone()),
            expected_scrobble_discovery_generation: Some(0),
            scrobble_discovery_previews: Some(false),
            lrclib_word_timing: Some(false),
            discovery_enabled: Some(true),
            discovery_seasonal_enabled: Some(true),
            discovery_track_count: Some(
                r#"{"Balanced":10,"Conservative":10,"Adventurous":10}"#.into(),
            ),
            auto_delete_enabled: Some(false),
            endless_feel: Some(" Balanced ".into()),
            ..Default::default()
        };
        for existing in [false, true] {
            if existing {
                UserSettings::upsert_in(&db, &ctx.user_id, UpdateUserSettings::default())
                    .await
                    .unwrap();
            }
            let changes = || sqlx::query_scalar::<_, i64>("SELECT total_changes()").fetch_one(&db);
            let before = changes().await.unwrap();
            let rev = crate::events::current_revisions(&ctx.id());
            let result = update_in_detailed(&db, &of, None, &ctx, edit.clone())
                .await
                .unwrap();
            assert!(result.empty_profiles_to_generate.is_empty());
            assert!(result.settings.playlist_repairs.is_empty());
            assert_eq!(changes().await.unwrap(), before);
            assert_eq!(crate::events::current_revisions(&ctx.id()), rev);
            assert!(navi.asked().is_empty());
        }
    }

    #[tokio::test]
    async fn disjoint_edits_merge_and_conflicts_leave_the_entire_edit_unsaved() {
        let db = test_db::migrated().await;
        let ctx = test_ctx("mixed");
        folder_of(&db, &ctx.user_id).await;
        sqlx::query(
            "INSERT INTO user_settings(user_id, discovery_track_count) VALUES ('mixed', 32)",
        )
        .execute(&db)
        .await
        .unwrap();
        let edit = |values: &str| UpdateUserSettings {
            expected_user_id: Some("mixed".into()),
            expected_discovery_track_count: Some("32".into()),
            discovery_track_count: Some(values.into()),
            ..Default::default()
        };
        update_in(
            &db,
            &NOT_LINKED,
            None,
            &ctx,
            edit(r#"{"Conservative":17,"Balanced":10,"Adventurous":12}"#),
        )
        .await
        .unwrap();
        let merged = update_in(
            &db,
            &NOT_LINKED,
            None,
            &ctx,
            edit(r#"{"Conservative":10,"Balanced":2,"Adventurous":12}"#),
        )
        .await
        .unwrap();
        assert_eq!(merged.track_count_for_profile("Conservative"), 17);
        assert_eq!(merged.track_count_for_profile("Balanced"), 2);
        assert_eq!(merged.track_count_for_profile("Adventurous"), 12);
        for conflict in [
            UpdateUserSettings {
                accept_shares: Some(false),
                ..edit(r#"{"Conservative":10,"Balanced":8,"Adventurous":12}"#)
            },
            UpdateUserSettings {
                expected_endless_feel: Some("tight".into()),
                endless_feel: Some("adventurous".into()),
                accept_shares: Some(false),
                ..Default::default()
            },
        ] {
            assert!(update_in(&db, &NOT_LINKED, None, &ctx, conflict)
                .await
                .is_err());
        }
        assert_eq!(get_in(&db, &ctx).await.unwrap(), merged);
    }

    #[test]
    fn editing_one_mix_preserves_an_unusual_value_and_an_absent_profile() {
        let old = UserSettings {
            discovery_lifetime_days: r#"{"Balanced":112,"custom":-1}"#.into(),
            ..Default::default()
        };
        let edit = UpdateUserSettings {
            discovery_lifetime_days: Some(
                r#"{"Conservative":7,"Balanced":112,"Adventurous":9}"#.into(),
            ),
            expected_discovery_lifetime_days: Some(old.discovery_lifetime_days.clone()),
            ..Default::default()
        };
        let checked = checked_against(edit, &old).unwrap();
        let map: Value =
            serde_json::from_str(checked.discovery_lifetime_days.as_deref().unwrap()).unwrap();
        assert_eq!(
            map,
            serde_json::json!({"Balanced":112,"Adventurous":9,"custom":-1})
        );
    }

    #[tokio::test]
    async fn a_retry_repairs_only_the_failed_action_and_skips_a_reenabled_playlist() {
        let db = test_db::migrated().await;
        let ctx = test_ctx("playlist-repairs");
        folder_of(&db, &ctx.user_id).await;
        UserSettings::update_discovery_playlist_id_in(&db, &ctx.user_id, "Balanced", ADVENT)
            .await
            .unwrap();
        let rename = UpdateUserSettings {
            discovery_playlist_name: Some(
                r#"{"Conservative":"Comfort Zone","Balanced":"Home","Adventurous":"Deep Cuts"}"#
                    .into(),
            ),
            ..Default::default()
        };
        let saved = update_in(&db, &NOT_LINKED, None, &ctx, rename.clone())
            .await
            .unwrap();
        assert_eq!(
            saved.playlist_repairs,
            [PlaylistRepair::Rename("Balanced".into())]
        );
        let navi = NavidromeStub::start();
        let path = format!("/api/playlist/{ADVENT}");
        let existing = native_playlist(ADVENT, "Fresh Picks", 2, false, Some(DISCOVERY_RULES));
        navi.answer(&path, &[&existing]);
        let of = NavidromeFor(Ok(navi.client()));
        let live = update_in(&db, &of, None, &ctx, rename).await.unwrap();
        assert!(navi.asked().is_empty());
        let changes = || sqlx::query_scalar::<_, i64>("SELECT total_changes()").fetch_one(&db);
        let before = changes().await.unwrap();
        let result = reconcile_changes(
            &db,
            &of,
            None,
            &ctx,
            &live,
            PlaylistChange::Retry(&saved.playlist_repairs),
        )
        .await;
        assert_eq!(result, (vec![], vec![]));
        assert_eq!(navi.posted(&path), ["", r#"{"name":"Home"}"#]);
        let stale = [PlaylistRepair::Remove("Balanced".into())];
        let result =
            reconcile_changes(&db, &of, None, &ctx, &live, PlaylistChange::Retry(&stale)).await;
        assert_eq!(result, (vec![], vec![]));
        assert_eq!(navi.asked(), ["/auth/login", path.as_str(), path.as_str()]);
        assert_eq!(changes().await.unwrap(), before);
    }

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
    async fn lrclib_word_timing_requires_each_listener_to_opt_in() {
        let db = test_db::migrated().await;
        let alice = test_ctx("alice");
        let bob = test_ctx("bob");
        for ctx in [&alice, &bob] {
            folder_of(&db, &ctx.user_id).await;
            assert!(!get_in(&db, ctx).await.unwrap().lrclib_word_timing);
        }
        for expected_user_id in [None, Some(bob.user_id.clone())] {
            let edit = UpdateUserSettings {
                expected_user_id,
                lrclib_word_timing: Some(true),
                ..Default::default()
            };
            assert!(update_in(&db, &NOT_LINKED, None, &alice, edit)
                .await
                .is_err());
        }
        assert!(!get_in(&db, &alice).await.unwrap().lrclib_word_timing);
        for enabled in [true, false] {
            let edit = UpdateUserSettings {
                expected_user_id: Some(alice.user_id.clone()),
                lrclib_word_timing: Some(enabled),
                ..Default::default()
            };
            let saved = update_in(&db, &NOT_LINKED, None, &alice, edit)
                .await
                .unwrap();
            assert_eq!(saved.lrclib_word_timing, enabled);
            assert_eq!(
                get_in(&db, &alice).await.unwrap().lrclib_word_timing,
                enabled
            );
            assert!(!get_in(&db, &bob).await.unwrap().lrclib_word_timing);
        }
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
    async fn turning_seasonal_mixes_on_again_brings_back_the_playlist_of_a_kept_song() {
        let db = test_db::migrated().await;
        let folder_id = folder_of(&db, "alice").await;
        let alice = test_ctx("alice");
        let mix = serde_json::json!({
            "slug": "polka", "kind": "seasonal", "custom_name": "Polka", "theme_tags": ["polka"],
        });
        let mix = serde_json::from_value(mix).unwrap();
        crate::core::contextual::upsert_mix_definition_in(&db, &alice, mix).await.unwrap();
        let dir = tempfile::tempdir().unwrap();
        let kept = dir.path().join("alice/Tune.flac");
        std::fs::create_dir_all(kept.parent().unwrap()).unwrap();
        std::fs::write(&kept, b"audio").unwrap();
        sqlx::query("UPDATE folders SET path = ?")
            .bind(kept.parent().unwrap().to_str().unwrap())
            .execute(&db)
            .await
            .unwrap();
        sqlx::query(
            "INSERT INTO discovery_tracks
             (id, title, artist, album, path, folder_id, profile, status, pack_slug, promoted_path)
             VALUES ('kept', 'Tune', 'Act', 'LP', '/staged', ?, 'Seasonal:polka', 'Promoted',
                     'polka', ?)",
        )
        .bind(&folder_id)
        .bind(kept.to_str().unwrap())
        .execute(&db)
        .await
        .unwrap();

        let navi = NavidromeStub::start();
        navi.answer("/api/playlist", &[&native_playlist("pl", "Polka", 1, false, None)]);
        let of = NavidromeFor(Ok(navi.client()));
        for on in [false, true] {
            let update = UpdateUserSettings {
                discovery_seasonal_enabled: Some(on),
                ..Default::default()
            };
            update_in(&db, &of, Some(dir.path()), &alice, update).await.unwrap();
        }
        let made = navi.posted("/api/playlist");
        assert_eq!(made.len(), 1);
        assert!(made[0].contains("alice/Tune.flac"), "{}", made[0]);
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
