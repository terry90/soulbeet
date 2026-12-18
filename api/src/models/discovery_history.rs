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

    /// Update the outcome for a track (e.g., promoted, removed, expired), matching
    /// canonically so punctuation, diacritic, and edition differences match existing rows.
    /// Never downgrades an already-permanent outcome (`removed`, `rejected`, `promoted`) back to
    /// `expired`.
    pub(crate) async fn update_outcome_in(
        db: &sqlx::SqlitePool,
        user_id: &str,
        artist: &str,
        track: &str,
        outcome: &str,
    ) -> Result<(), String> {
        let target = seen_key(artist, track);
        let setting_expired = outcome.trim().eq_ignore_ascii_case("expired");
        let rows = sqlx::query_as::<_, (String, String, String, String)>(
            "SELECT id, artist, track, outcome FROM discovery_history WHERE user_id = ?",
        )
        .bind(user_id)
        .fetch_all(db)
        .await
        .map_err(|e| e.to_string())?;
        for (id, row_artist, row_track, existing_outcome) in rows {
            if seen_key(&row_artist, &row_track) == target {
                if setting_expired && is_permanent_outcome(&existing_outcome) {
                    continue;
                }
                sqlx::query("UPDATE discovery_history SET outcome = ? WHERE id = ?")
                    .bind(outcome)
                    .bind(&id)
                    .execute(db)
                    .await
                    .map_err(|e| e.to_string())?;
            }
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

/// Discovery tracks the user dropped or removed from a core profile in the last
/// `ARTIST_DROP_WINDOW_DAYS` days, counted per artist: the artist's name as first seen and
/// the number of distinct dropped tracks. Seasonal pack drops (profile `Seasonal:<slug>`)
/// do not count. A history row is dated by its suggestion; a `discovery_rejections` row
/// dates the drop itself but names no profile, so it counts only for a track a core
/// profile's history marks dropped. An artist the user kept (promoted) any track of is
/// left out: they like some of their music.
#[cfg(feature = "server")]
pub(crate) async fn artist_drop_counts_in(
    db: &sqlx::SqlitePool,
    user_id: &str,
) -> Result<Vec<(String, u32)>, String> {
    use shared::recommendation::{discovery_name, DiscoveryProfile};
    use std::collections::{HashMap, HashSet};

    let history = sqlx::query_as::<_, (String, String, String, String, String)>(
        "SELECT artist, track, profile, outcome, created_at FROM discovery_history \
         WHERE user_id = ? AND lower(trim(outcome)) IN ('promoted', 'rejected', 'removed')",
    )
    .bind(user_id)
    .fetch_all(db)
    .await
    .map_err(|e| e.to_string())?;
    let rejections = sqlx::query_as::<_, (String, String, String)>(
        "SELECT artist, track, created_at FROM discovery_rejections WHERE user_id = ?",
    )
    .bind(user_id)
    .fetch_all(db)
    .await
    .map_err(|e| e.to_string())?;

    let cutoff = Utc::now() - Duration::days(ARTIST_DROP_WINDOW_DAYS);
    let recent =
        |created_at: &str| parse_history_timestamp(created_at).is_none_or(|ts| ts >= cutoff);
    let mut kept: HashSet<String> = HashSet::new();
    let mut core_drops: HashSet<String> = HashSet::new();
    let mut dropped: HashMap<String, (String, HashSet<String>)> = HashMap::new();
    let mut drop_one = |artist: &str, track: &str| {
        let name = discovery_name(artist);
        if name.is_empty() {
            return;
        }
        dropped
            .entry(name)
            .or_insert_with(|| (artist.to_string(), HashSet::new()))
            .1
            .insert(seen_key(artist, track));
    };
    for (artist, track, profile, outcome, created_at) in &history {
        match outcome.trim().to_ascii_lowercase().as_str() {
            "promoted" => {
                kept.insert(discovery_name(artist));
            }
            "rejected" | "removed" if DiscoveryProfile::NAMES.contains(&profile.trim()) => {
                core_drops.insert(seen_key(artist, track));
                if recent(created_at) {
                    drop_one(artist, track);
                }
            }
            _ => {}
        }
    }
    for (artist, track, created_at) in &rejections {
        if recent(created_at) && core_drops.contains(&seen_key(artist, track)) {
            drop_one(artist, track);
        }
    }
    let mut counts: Vec<(String, u32)> = dropped
        .into_iter()
        .filter(|(name, _)| !kept.contains(name))
        .map(|(_, (artist, tracks))| (artist, tracks.len() as u32))
        .collect();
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

    /// A drop as staging records it (reason `removed`), `days_ago` days ago.
    async fn rejection_row(db: &sqlx::SqlitePool, artist: &str, track: &str, days_ago: i64) {
        crate::models::contextual::DiscoveryRejectionRow::record_in(
            db,
            SEEDED_ADMIN_ID,
            artist,
            track,
            None,
            "removed",
        )
        .await
        .unwrap();
        let created_at = (Utc::now() - Duration::days(days_ago))
            .format("%Y-%m-%d %H:%M:%S")
            .to_string();
        sqlx::query(
            "UPDATE discovery_rejections SET created_at = ? \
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
