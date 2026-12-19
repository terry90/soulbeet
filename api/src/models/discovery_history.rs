use serde::{Deserialize, Serialize};
use shared::recommendation::canonical_track_key;

#[cfg(feature = "server")]
use chrono::{DateTime, Duration, NaiveDateTime, Utc};
#[cfg(feature = "server")]
use crate::db::DB;
#[cfg(feature = "server")]
use uuid::Uuid;

/// Cooldown window (in days) before an expired or previously suggested discovery track may be
/// surfaced again. Permanently removed, rejected, or promoted tracks are never resurfaced.
#[cfg(feature = "server")]
pub(crate) const DISCOVERY_HISTORY_COOLDOWN_DAYS: i64 = 90;

#[derive(Clone, Debug, Serialize, Deserialize)]
#[cfg_attr(feature = "server", derive(sqlx::FromRow))]
pub struct DiscoveryHistoryRow {
    pub id: String,
    pub user_id: String,
    pub artist: String,
    pub track: String,
    pub profile: String,
    pub outcome: String,
    pub created_at: String,
}

#[cfg(feature = "server")]
impl DiscoveryHistoryRow {
    /// Record a track as suggested to a user for a specific profile.
    pub async fn record(
        user_id: &str,
        artist: &str,
        track: &str,
        profile: &str,
    ) -> Result<(), String> {
        let id = Uuid::new_v4().to_string();
        sqlx::query(
            "INSERT INTO discovery_history (id, user_id, artist, track, profile) VALUES (?, ?, ?, ?, ?)"
        )
        .bind(&id).bind(user_id).bind(artist).bind(track).bind(profile)
        .execute(&*DB).await.map_err(|e| e.to_string())?;
        Ok(())
    }

    pub(crate) fn profile_for(track: &shared::navidrome::DiscoveryTrack) -> String {
        match track
            .pack_slug
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            Some(slug) => format!("Seasonal:{slug}"),
            None => track.profile.clone(),
        }
    }

    /// Only resolve the latest open suggestion in this profile. A song can recur after expiry.
    pub(crate) async fn update_outcome_in(
        db: &sqlx::SqlitePool,
        user_id: &str,
        artist: &str,
        track: &str,
        profile: &str,
        outcome: &str,
    ) -> Result<(), String> {
        let target = seen_key(artist, track);
        let rows = sqlx::query_as::<_, (String, String, String)>(
            "SELECT id, artist, track FROM discovery_history \
             WHERE user_id = ? AND profile = ? AND outcome = 'suggested' \
             ORDER BY created_at DESC, rowid DESC",
        )
        .bind(user_id)
        .bind(profile)
        .fetch_all(db)
        .await
        .map_err(|e| e.to_string())?;
        if let Some((id, _, _)) = rows.into_iter().find(|(_, a, t)| seen_key(a, t) == target) {
            sqlx::query(
                "UPDATE discovery_history SET outcome = ? WHERE id = ? AND outcome = 'suggested'",
            )
            .bind(outcome)
            .bind(id)
            .execute(db)
            .await
            .map_err(|e| e.to_string())?;
        } else if is_permanent_outcome(outcome) {
            // Staging and recording a suggestion are separate writes.
            sqlx::query(
                "INSERT INTO discovery_history (id, user_id, artist, track, profile, outcome) \
                 VALUES (?, ?, ?, ?, ?, ?)",
            )
            .bind(Uuid::new_v4().to_string())
            .bind(user_id)
            .bind(artist)
            .bind(track)
            .bind(profile)
            .bind(outcome)
            .execute(db)
            .await
            .map_err(|e| e.to_string())?;
        }
        Ok(())
    }

    #[cfg(test)]
    pub(crate) async fn was_suggested_in(
        db: &sqlx::SqlitePool,
        user_id: &str,
        artist: &str,
        track: &str,
    ) -> Result<bool, String> {
        let target = seen_key(artist, track);
        let rows = sqlx::query_as::<_, (String, String)>(
            "SELECT artist, track FROM discovery_history WHERE user_id = ?",
        )
        .bind(user_id)
        .fetch_all(db)
        .await
        .map_err(|e| e.to_string())?;
        Ok(rows.iter().any(|(a, t)| seen_key(a, t) == target))
    }

    #[cfg(test)]
    pub(crate) async fn get_suggested_keys_in(
        db: &sqlx::SqlitePool,
        user_id: &str,
    ) -> Result<std::collections::HashSet<String>, String> {
        let rows = sqlx::query_as::<_, (String, String)>(
            "SELECT artist, track FROM discovery_history WHERE user_id = ?",
        )
        .bind(user_id)
        .fetch_all(db)
        .await
        .map_err(|e| e.to_string())?;
        Ok(rows.iter().map(|(a, t)| seen_key(a, t)).collect())
    }

    /// Returns canonical track keys that must be excluded from new discovery recommendations and
    /// downloads:
    /// - `removed`, `rejected`, and `promoted` outcomes are excluded permanently.
    /// - `expired` and `suggested` outcomes are excluded for `cooldown_days` from `created_at`.
    pub(crate) async fn active_exclusion_keys_in(
        db: &sqlx::SqlitePool,
        user_id: &str,
        cooldown_days: i64,
    ) -> Result<std::collections::HashSet<String>, String> {
        Self::active_exclusion_keys_at_in(db, user_id, cooldown_days, Utc::now()).await
    }

    pub(crate) async fn active_exclusion_keys_at_in(
        db: &sqlx::SqlitePool,
        user_id: &str,
        cooldown_days: i64,
        now: DateTime<Utc>,
    ) -> Result<std::collections::HashSet<String>, String> {
        let rows = sqlx::query_as::<_, (String, String, String, String)>(
            "SELECT artist, track, outcome, created_at FROM discovery_history WHERE user_id = ?",
        )
        .bind(user_id)
        .fetch_all(db)
        .await
        .map_err(|e| e.to_string())?;
        let cutoff = now - Duration::days(cooldown_days.max(0));
        let mut keys = std::collections::HashSet::with_capacity(rows.len());
        for (artist, track, outcome, created_at) in rows {
            let still_in_cooldown = if is_permanent_outcome(&outcome) {
                true
            } else {
                parse_history_timestamp(&created_at).is_none_or(|ts| ts >= cutoff)
            };
            if still_in_cooldown {
                keys.insert(seen_key(&artist, &track));
            }
        }
        Ok(keys)
    }
}

/// Drops older than this many days no longer count against an artist.
#[cfg(feature = "server")]
pub(crate) const ARTIST_DROP_WINDOW_DAYS: i64 = 180;

#[cfg(feature = "server")]
pub(crate) async fn artist_feedback_in(
    db: &sqlx::SqlitePool,
    user_id: &str,
) -> Result<shared::recommendation::KnownMusic, String> {
    let mut feedback = shared::recommendation::KnownMusic::default();
    for (artist, count) in artist_drop_counts_in(db, user_id).await? {
        feedback.add_artist_drops(&artist, count);
    }
    Ok(feedback)
}

/// Rejections carry the action time. Only infer the profile for old rows with
/// unambiguous history, since older releases updated every profile for a track.
#[cfg(feature = "server")]
pub(crate) async fn artist_drop_counts_in(
    db: &sqlx::SqlitePool,
    user_id: &str,
) -> Result<Vec<(String, u32)>, String> {
    use shared::recommendation::{canonical_track_parts, DiscoveryProfile};
    use std::collections::{HashMap, HashSet};

    struct Rejection {
        core: Option<bool>,
        recent: bool,
    }

    #[derive(Default)]
    struct DropHistory {
        core: bool,
        other: bool,
        recent: bool,
        rejection: Option<Rejection>,
    }

    #[derive(sqlx::FromRow)]
    struct Action {
        artist: String,
        track: String,
        profile: Option<String>,
        outcome: Option<String>,
        created_at: String,
    }

    let actions = sqlx::query_as::<_, Action>(
        "SELECT artist, track, profile, lower(trim(outcome)) AS outcome, created_at \
         FROM discovery_history WHERE user_id = ?1 \
           AND lower(trim(outcome)) IN ('promoted', 'rejected', 'removed') \
         UNION ALL \
         SELECT artist, track, profile, NULL, created_at FROM discovery_rejections \
         WHERE user_id = ?1 ORDER BY created_at",
    )
    .bind(user_id)
    .fetch_all(db)
    .await
    .map_err(|e| e.to_string())?;

    let now = Utc::now();
    let window = (now - Duration::days(ARTIST_DROP_WINDOW_DAYS))..=now;
    let mut kept = HashSet::new();
    let mut tracks: HashMap<_, DropHistory> = HashMap::new();
    let mut artists = HashMap::new();
    for action in actions {
        let (artist, title) = canonical_track_parts(&action.artist, &action.track);
        if artist.is_empty() || title.is_empty() {
            continue;
        }
        if action.outcome.as_deref() == Some("promoted") {
            kept.insert(artist);
            continue;
        }
        artists
            .entry(artist.clone())
            .or_insert((action.artist, 0u32));
        let drop = tracks.entry((artist, title)).or_default();
        let core = action
            .profile
            .as_deref()
            .map(|p| DiscoveryProfile::NAMES.contains(&p.trim()));
        let recent =
            parse_history_timestamp(&action.created_at).is_some_and(|ts| window.contains(&ts));
        if action.outcome.is_none() {
            drop.rejection = Some(Rejection { core, recent });
        } else if core == Some(true) {
            drop.core = true;
            drop.recent |= recent;
        } else {
            drop.other = true;
        }
    }
    for ((artist, _), drop) in tracks {
        let unambiguous = drop.core && !drop.other;
        let counts = match drop.rejection {
            Some(action) => action.recent && action.core.unwrap_or(unambiguous),
            None => drop.recent && unambiguous,
        };
        if !counts || kept.contains(&artist) {
            continue;
        }
        if let Some((_, count)) = artists.get_mut(&artist) {
            *count += 1;
        }
    }
    let mut counts: Vec<_> = artists.into_values().filter(|(_, n)| *n > 0).collect();
    counts.sort();
    Ok(counts)
}

#[cfg(feature = "server")]
fn is_permanent_outcome(outcome: &str) -> bool {
    matches!(
        outcome.trim().to_ascii_lowercase().as_str(),
        "removed" | "rejected" | "promoted"
    )
}

#[cfg(feature = "server")]
fn parse_history_timestamp(raw: &str) -> Option<DateTime<Utc>> {
    let trimmed = raw.trim();
    DateTime::parse_from_rfc3339(trimmed)
        .map(|dt| dt.with_timezone(&Utc))
        .or_else(|_| {
            NaiveDateTime::parse_from_str(trimmed, "%Y-%m-%d %H:%M:%S%.f")
                .map(|naive| naive.and_utc())
        })
        .ok()
}

/// The canonical key a Discovery run dedupes a track by. History, deletions, rejections,
/// live library tracks, and candidates all go through `canonical_track_key`, so their keys
/// match uniformly across punctuation, diacritics, and benign edition/remaster suffixes.
pub fn seen_key(artist: &str, track: &str) -> String {
    canonical_track_key(artist, track)
}

#[cfg(all(test, feature = "server"))]
mod tests {
    use super::*;
    use crate::db::test_db;
    use crate::security::SEEDED_ADMIN_ID;

    async fn history_row(db: &sqlx::SqlitePool, artist: &str, track: &str, outcome: &str) {
        dated_history_row(db, artist, track, "Balanced", outcome, 0).await;
    }

    /// A history row of `profile` suggested `days_ago` days ago.
    async fn dated_history_row(
        db: &sqlx::SqlitePool,
        artist: &str,
        track: &str,
        profile: &str,
        outcome: &str,
        days_ago: i64,
    ) {
        let created_at = (Utc::now() - Duration::days(days_ago))
            .format("%Y-%m-%d %H:%M:%S")
            .to_string();
        sqlx::query(
            "INSERT INTO discovery_history \
                (id, user_id, artist, track, profile, outcome, created_at) \
             VALUES (?, ?, ?, ?, ?, ?, ?)",
        )
        .bind(Uuid::new_v4().to_string())
        .bind(SEEDED_ADMIN_ID)
        .bind(artist)
        .bind(track)
        .bind(profile)
        .bind(outcome)
        .bind(created_at)
        .execute(db)
        .await
        .unwrap();
    }

    /// A rejection from before the source profile was stored.
    async fn rejection_row(db: &sqlx::SqlitePool, artist: &str, track: &str, days_ago: i64) {
        crate::models::contextual::DiscoveryRejectionRow::record_in(
            db,
            SEEDED_ADMIN_ID,
            artist,
            track,
            None,
            "removed",
            "Balanced",
        )
        .await
        .unwrap();
        let created_at = (Utc::now() - Duration::days(days_ago))
            .format("%Y-%m-%d %H:%M:%S")
            .to_string();
        sqlx::query(
            "UPDATE discovery_rejections SET profile = NULL, created_at = ? \
             WHERE user_id = ? AND artist = ? AND track = ?",
        )
        .bind(created_at)
        .bind(SEEDED_ADMIN_ID)
        .bind(artist)
        .bind(track)
        .execute(db)
        .await
        .unwrap();
    }

    #[tokio::test]
    async fn artist_drops_count_distinct_tracks_and_a_keep_forgives_the_artist() {
        let db = test_db::migrated().await;
        history_row(&db, "Vela Norte", "Foglight", "rejected").await;
        history_row(&db, "Vela Norte", "Tidewater", "removed").await;
        history_row(&db, "Vela Norte", "Harbor", "expired").await;
        history_row(&db, "Vela Norte", "Ember", "removed").await;
        history_row(&db, "Kept Artist", "One", "removed").await;
        history_row(&db, "Kept Artist", "Two", "promoted").await;
        // The same drop recorded in both places counts once.
        rejection_row(&db, "Vela Norte", "Foglight", 0).await;
        rejection_row(&db, "Vela Norte", "Ember", 0).await;

        let counts = artist_drop_counts_in(&db, SEEDED_ADMIN_ID).await.unwrap();
        assert_eq!(counts, vec![("Vela Norte".to_string(), 3)]);
        assert!(artist_drop_counts_in(&db, "nobody")
            .await
            .unwrap()
            .is_empty());
    }

    #[tokio::test]
    async fn artist_drops_count_only_drops_of_the_last_180_days() {
        let db = test_db::migrated().await;
        dated_history_row(&db, "Old Drops", "One", "Balanced", "removed", 200).await;
        dated_history_row(&db, "Old Drops", "Two", "Balanced", "removed", 200).await;
        rejection_row(&db, "Old Drops", "Two", 190).await;
        // Suggested long ago but dropped lately: the rejection dates the drop.
        dated_history_row(&db, "Late Drops", "One", "Conservative", "removed", 200).await;
        rejection_row(&db, "Late Drops", "One", 10).await;
        dated_history_row(&db, "Late Drops", "Two", "Adventurous", "removed", 30).await;

        let counts = artist_drop_counts_in(&db, SEEDED_ADMIN_ID).await.unwrap();
        assert_eq!(counts, vec![("Late Drops".to_string(), 2)]);
    }

    #[tokio::test]
    async fn legacy_mixed_profile_rejections_exclude_the_track_without_penalizing_the_artist() {
        const MIGRATION: i64 = 20261229000000;
        let db = test_db::migrated_before(MIGRATION).await;
        dated_history_row(&db, "Group", "One", "Balanced", "removed", 200).await;
        dated_history_row(&db, "Group", "One", "Seasonal:summer", "removed", 2).await;
        sqlx::query(
            "INSERT INTO discovery_rejections \
                (id, user_id, artist_key, track_key, artist, track) \
             VALUES ('legacy', ?, 'group', 'one', 'Group', 'One')",
        )
        .bind(SEEDED_ADMIN_ID)
        .execute(&db)
        .await
        .unwrap();
        test_db::apply_from(&db, MIGRATION).await;
        assert!(artist_drop_counts_in(&db, SEEDED_ADMIN_ID)
            .await
            .unwrap()
            .is_empty());
        let exclusions = crate::models::contextual::DiscoveryRejectionRow::keys_for_user_in(
            &db,
            SEEDED_ADMIN_ID,
        )
        .await
        .unwrap();
        assert!(exclusions.contains(&seen_key("Group", "One")));
    }

    #[tokio::test]
    async fn action_time_and_profile_override_an_older_or_ambiguous_suggestion() {
        let db = test_db::migrated().await;
        dated_history_row(&db, "Artist", "First", "Balanced", "removed", 200).await;
        dated_history_row(&db, "Artist", "Second", "Balanced", "removed", 1).await;
        for (track, profile) in [("First", "Balanced"), ("Second", "Seasonal:summer")] {
            crate::models::contextual::DiscoveryRejectionRow::record_in(
                &db,
                SEEDED_ADMIN_ID,
                "Artist",
                track,
                None,
                "removed",
                profile,
            )
            .await
            .unwrap();
        }
        assert_eq!(
            artist_drop_counts_in(&db, SEEDED_ADMIN_ID).await.unwrap(),
            [("Artist".to_string(), 1)]
        );
        for time in ["2000-01-01 00:00:00", "invalid", "2999-01-01 00:00:00"] {
            sqlx::query("UPDATE discovery_rejections SET created_at = ? WHERE track = 'First'")
                .bind(time)
                .execute(&db)
                .await
                .unwrap();
            assert!(artist_drop_counts_in(&db, SEEDED_ADMIN_ID)
                .await
                .unwrap()
                .is_empty());
        }
    }

    #[tokio::test]
    async fn artist_drops_count_only_core_profile_drops() {
        let db = test_db::migrated().await;
        let pack = "Seasonal:winter_holiday";
        dated_history_row(&db, "Holiday Act", "Carol", pack, "removed", 5).await;
        rejection_row(&db, "Holiday Act", "Carol", 5).await;
        dated_history_row(&db, "Holiday Act", "Bells", pack, "removed", 5).await;
        rejection_row(&db, "Holiday Act", "Bells", 5).await;
        // No core history row says which profile this drop came from.
        rejection_row(&db, "Holiday Act", "Snow", 5).await;
        dated_history_row(&db, "Holiday Act", "Daylight", "Balanced", "removed", 5).await;

        let counts = artist_drop_counts_in(&db, SEEDED_ADMIN_ID).await.unwrap();
        assert_eq!(counts, vec![("Holiday Act".to_string(), 1)]);
    }

    async fn suggest(db: &sqlx::SqlitePool, artist: &str, track: &str) {
        sqlx::query(
            "INSERT INTO discovery_history (id, user_id, artist, track, profile) \
             VALUES (?, 'alice', ?, ?, 'Conservative')",
        )
        .bind(Uuid::new_v4().to_string())
        .bind(artist)
        .bind(track)
        .execute(db)
        .await
        .unwrap();
    }

    #[tokio::test]
    async fn a_suggested_track_is_seen_under_its_candidate_key_in_any_script() {
        let db = test_db::migrated().await;
        let tracks = [
            ("Мумий Тролль", "Контрабанды"),
            ("Till Lindemann", "Übers Meer"),
            ("Marrow Choir", "O Holy Night"),
        ];
        for (artist, track) in tracks {
            suggest(&db, artist, track).await;
        }

        let seen = DiscoveryHistoryRow::get_suggested_keys_in(&db, "alice")
            .await
            .unwrap();

        for (artist, track) in tracks {
            assert!(
                seen.contains(&seen_key(artist, track)),
                "{artist} - {track} not in {seen:?}"
            );
        }
        // The engine may name it in another case.
        assert!(seen.contains(&seen_key("МУМИЙ ТРОЛЛЬ", "КОНТРАБАНДЫ")));
    }

    #[test]
    fn seen_key_folds_letters_of_any_script_and_drops_their_marks() {
        assert_eq!(
            seen_key("Мумий Тролль", "Контрабанды"),
            "мумии тролль:контрабанды"
        );
        assert_eq!(
            seen_key("Till Lindemann", "Übers Meer"),
            "till lindemann:ubers meer"
        );
        assert_eq!(seen_key("SKÁLD", "Ódinn"), seen_key("Skald", "Odinn"));
        assert_eq!(
            seen_key("Marrow Choir", "O Holy Night"),
            "marrow choir:o holy night"
        );
        assert_eq!(
            seen_key("Guns N' Roses", "Sweet Child o' Mine"),
            seen_key("Guns N Roses", "Sweet Child O Mine")
        );
        assert_eq!(
            seen_key("Pink Floyd", "Time (2011 Remaster)"),
            seen_key("Pink Floyd", "Time")
        );
    }

    #[tokio::test]
    async fn history_lookups_and_outcome_updates_match_across_punctuation_and_remasters() {
        let db = test_db::migrated().await;
        suggest(&db, "Guns N' Roses", "Sweet Child o' Mine (2011 Remaster)").await;

        assert!(
            DiscoveryHistoryRow::was_suggested_in(&db, "alice", "Guns N Roses", "Sweet Child O Mine")
                .await
                .unwrap()
        );
        DiscoveryHistoryRow::update_outcome_in(
            &db,
            "alice",
            "Guns N Roses",
            "Sweet Child O Mine",
            "Conservative",
            "removed",
        )
        .await
        .unwrap();

        let outcome: String = sqlx::query_scalar(
            "SELECT outcome FROM discovery_history WHERE user_id = 'alice' LIMIT 1",
        )
        .fetch_one(&db)
        .await
        .unwrap();
        assert_eq!(outcome, "removed");
    }

    #[tokio::test]
    async fn active_exclusion_keys_enforce_permanent_removals_and_90_day_cooldown() {
        let db = test_db::migrated().await;
        let now = Utc::now();
        let recent = (now - Duration::days(30)).format("%Y-%m-%d %H:%M:%S").to_string();
        let old = (now - Duration::days(120)).format("%Y-%m-%d %H:%M:%S").to_string();

        for (id, artist, track, outcome, created_at) in [
            ("h1", "Artist A", "Removed Old", "removed", old.as_str()),
            ("h2", "Artist B", "Rejected Old", "rejected", old.as_str()),
            ("h3", "Artist C", "Promoted Old", "promoted", old.as_str()),
            ("h4", "Artist D", "Expired Recent", "expired", recent.as_str()),
            ("h5", "Artist E", "Expired Old", "expired", old.as_str()),
            ("h6", "Artist F", "Suggested Recent", "suggested", recent.as_str()),
            ("h7", "Artist G", "Suggested Old", "suggested", old.as_str()),
        ] {
            sqlx::query(
                "INSERT INTO discovery_history (id, user_id, artist, track, profile, outcome, created_at) \
                 VALUES (?, 'alice', ?, ?, 'Balanced', ?, ?)",
            )
            .bind(id)
            .bind(artist)
            .bind(track)
            .bind(outcome)
            .bind(created_at)
            .execute(&db)
            .await
            .unwrap();
        }

        let excluded = DiscoveryHistoryRow::active_exclusion_keys_at_in(
            &db,
            "alice",
            DISCOVERY_HISTORY_COOLDOWN_DAYS,
            now,
        )
        .await
        .unwrap();

        assert!(excluded.contains(&seen_key("Artist A", "Removed Old")));
        assert!(excluded.contains(&seen_key("Artist B", "Rejected Old")));
        assert!(excluded.contains(&seen_key("Artist C", "Promoted Old")));
        assert!(excluded.contains(&seen_key("Artist D", "Expired Recent")));
        assert!(excluded.contains(&seen_key("Artist F", "Suggested Recent")));
        assert!(!excluded.contains(&seen_key("Artist E", "Expired Old")));
        assert!(!excluded.contains(&seen_key("Artist G", "Suggested Old")));
    }
}
