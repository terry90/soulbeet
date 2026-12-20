use serde::{Deserialize, Serialize};
use shared::recommendation::Candidate;

#[cfg(feature = "server")]
use crate::db::DB;
#[cfg(feature = "server")]
use shared::recommendation::{artist_drop_factor, DiscoveryProfile, KnownMusic};
#[cfg(feature = "server")]
use uuid::Uuid;

#[derive(Clone, Debug, Serialize, Deserialize)]
#[cfg_attr(feature = "server", derive(sqlx::FromRow))]
pub struct DiscoveryCandidateRow {
    pub id: String,
    pub user_id: String,
    pub artist: String,
    pub track: String,
    pub album: Option<String>,
    pub score: f64,
    #[cfg(feature = "server")]
    #[serde(skip)]
    artist_drop_factor: f64,
    pub signals: String,
    pub source: String,
    pub profile: String,
    pub used: bool,
    pub created_at: String,
}

impl From<DiscoveryCandidateRow> for Candidate {
    fn from(row: DiscoveryCandidateRow) -> Self {
        Candidate {
            artist: row.artist,
            track: row.track,
            album: row.album,
            mbid: None,
            score: row.score,
            signals: serde_json::from_str(&row.signals).unwrap_or_default(),
            source: row.source,
            artist_listener_count: None,
            primary_genre: None,
            release_year: None,
            artist_mbid: None,
            reason: None,
            culture_bucket: None,
        }
    }
}

/// Replace the multiplier applied at generation time, including after a keep or expiry.
#[cfg(feature = "server")]
fn current_score(
    feedback: &KnownMusic,
    artist: &str,
    score: f64,
    stored_factor: f64,
) -> Option<f64> {
    let factor = artist_drop_factor(feedback.artist_drops(artist))?;
    Some(score * (factor / stored_factor))
}

#[cfg(feature = "server")]
impl DiscoveryCandidateRow {
    pub(crate) async fn upsert_batch_in(
        conn: &mut sqlx::SqliteConnection,
        user_id: &str,
        profile: &str,
        candidates: &[Candidate],
        skip_live_recordings: bool,
        known: &KnownMusic,
    ) -> Result<(), String> {
        for c in candidates {
            let Some(factor) = artist_drop_factor(known.artist_drops(&c.artist)) else {
                continue;
            };
            let id = Uuid::new_v4().to_string();
            let signals = serde_json::to_string(&c.signals).unwrap_or_default();
            sqlx::query(
                "INSERT INTO discovery_candidates (id, user_id, artist, track, album, score, signals, source, profile, skip_live_recordings, artist_drop_factor)
                 VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)
                 ON CONFLICT(user_id, profile, artist, track) DO UPDATE SET
                   album = excluded.album, skip_live_recordings = excluded.skip_live_recordings,
                   score = excluded.score, signals = excluded.signals, source = excluded.source,
                   artist_drop_factor = excluded.artist_drop_factor,
                   created_at = datetime('now')",
            )
            .bind(&id)
            .bind(user_id)
            .bind(&c.artist)
            .bind(&c.track)
            .bind(&c.album)
            .bind(c.score)
            .bind(&signals)
            .bind(&c.source)
            .bind(profile)
            .bind(skip_live_recordings)
            .bind(factor)
            .execute(&mut *conn)
            .await
            .map_err(|e| e.to_string())?;
        }
        Ok(())
    }

    pub async fn get_unused(
        user_id: &str,
        profile: &str,
        limit: u32,
    ) -> Result<Vec<Candidate>, String> {
        Self::get_unused_in(&DB, user_id, profile, limit).await
    }

    pub(crate) async fn get_unused_in(
        db: &sqlx::SqlitePool,
        user_id: &str,
        profile: &str,
        limit: u32,
    ) -> Result<Vec<Candidate>, String> {
        let rows = sqlx::query_as::<_, Self>(
            "SELECT * FROM discovery_candidates WHERE user_id = ?1 AND profile = ?2 AND used = 0
             AND skip_live_recordings = COALESCE(
                 (SELECT discovery_skip_live_recordings FROM user_settings WHERE user_id = ?1), 1)",
        )
        .bind(user_id)
        .bind(profile)
        .fetch_all(db)
        .await
        .map_err(|e| e.to_string())?;
        if rows.is_empty() {
            return Ok(Vec::new());
        }
        // Suppressed artists must not consume a page slot.
        let feedback = super::discovery_history::artist_feedback_in(db, user_id).await?;
        let mut candidates: Vec<Candidate> = rows
            .into_iter()
            .filter_map(|mut row| {
                row.score =
                    current_score(&feedback, &row.artist, row.score, row.artist_drop_factor)?;
                Some(row.into())
            })
            .collect();
        candidates.sort_by(|a, b| b.score.total_cmp(&a.score));
        candidates.truncate(limit as usize);
        Ok(candidates)
    }

    /// Returns canonical track keys for unused candidates currently stored for `user_id` under
    /// profiles *other* than `excluding_profiles`, so single-profile inline regeneration preserves
    /// cross-profile disjointness.
    pub(crate) async fn unused_keys_for_other_profiles_in(
        db: &sqlx::SqlitePool,
        user_id: &str,
        excluding_profiles: &[&str],
    ) -> Result<std::collections::HashSet<String>, String> {
        let rows = sqlx::query_as::<_, (String, String, String)>(
            "SELECT profile, artist, track FROM discovery_candidates WHERE user_id = ?1 AND used = 0
             AND skip_live_recordings = COALESCE(
                 (SELECT discovery_skip_live_recordings FROM user_settings WHERE user_id = ?1), 1)",
        )
        .bind(user_id)
        .fetch_all(db)
        .await
        .map_err(|e| e.to_string())?;
        Ok(rows
            .into_iter()
            .filter(|(profile, _, _)| {
                !excluding_profiles
                    .iter()
                    .any(|p| p.eq_ignore_ascii_case(profile))
            })
            .map(|(_, artist, track)| {
                shared::recommendation::CandidateSet::key(&artist, &track)
            })
            .collect())
    }

    pub async fn mark_used(
        user_id: &str,
        profile: &str,
        artist: &str,
        track: &str,
    ) -> Result<(), String> {
        sqlx::query(
            "UPDATE discovery_candidates SET used = 1 WHERE user_id = ? AND profile = ? AND lower(artist) = lower(?) AND lower(track) = lower(?)",
        )
        .bind(user_id)
        .bind(profile)
        .bind(artist)
        .bind(track)
        .execute(&*DB)
        .await
        .map_err(|e| e.to_string())?;
        Ok(())
    }

    pub async fn clear_for_user(user_id: &str) -> Result<(), String> {
        sqlx::query("DELETE FROM discovery_candidates WHERE user_id = ?")
            .bind(user_id)
            .execute(&*DB)
            .await
            .map_err(|e| e.to_string())?;
        Ok(())
    }

    pub(crate) async fn clear_for_user_profile_in(
        conn: &mut sqlx::SqliteConnection,
        user_id: &str,
        profile: &str,
    ) -> Result<(), String> {
        sqlx::query("DELETE FROM discovery_candidates WHERE user_id = ? AND profile = ?")
            .bind(user_id)
            .bind(profile)
            .execute(conn)
            .await
            .map_err(|e| e.to_string())?;
        Ok(())
    }
}

/// Normalizes `(artist, title, profile)` identically for `discovery_candidates` and
/// `discovery_tracks` score lookups.
#[cfg(feature = "server")]
pub fn score_lookup_key(artist: &str, title: &str, profile: &str) -> (String, String, String) {
    let (artist_key, title_key) = shared::recommendation::canonical_track_parts(artist, title);
    (artist_key, title_key, profile.trim().to_ascii_lowercase())
}

/// Returns the latest (and highest-scoring on ties) finite candidate score per normalized
/// `(artist, title, profile)` for `user_id`.
#[cfg(feature = "server")]
pub async fn scores_for_user_in(
    db: &sqlx::SqlitePool,
    user_id: &str,
) -> Result<std::collections::HashMap<(String, String, String), f64>, String> {
    let rows = sqlx::query_as::<_, (String, String, String, f64, f64)>(
        "SELECT artist, track, profile, score, artist_drop_factor
         FROM discovery_candidates
         WHERE user_id = ?
         ORDER BY created_at DESC, score / artist_drop_factor DESC",
    )
    .bind(user_id)
    .fetch_all(db)
    .await
    .map_err(|e| e.to_string())?;

    let feedback = super::discovery_history::artist_feedback_in(db, user_id).await?;
    let mut scores = std::collections::HashMap::with_capacity(rows.len());
    for (artist, track, profile, score, stored_factor) in rows {
        // Missing scores get the median in triage. Give suppressed tracks zero
        // while leaving staged music available for the listener's decision.
        let score = current_score(&feedback, &artist, score, stored_factor).unwrap_or(0.0);
        if !score.is_finite() {
            continue;
        }
        let key = score_lookup_key(&artist, &track, &profile);
        scores.entry(key).or_insert(score);
    }
    // A successful pool refresh can remove candidates that are still staged.
    if feedback
        .dropped_artists
        .values()
        .any(|&n| artist_drop_factor(n).is_none())
    {
        for track in
            super::discovery_playlist::DiscoveryTrackRow::pending_for_user_in(db, user_id).await?
        {
            if !track.is_seasonal()
                && DiscoveryProfile::NAMES.contains(&track.profile.trim())
                && artist_drop_factor(feedback.artist_drops(&track.artist)).is_none()
            {
                scores.insert(
                    score_lookup_key(&track.artist, &track.title, &track.profile),
                    0.0,
                );
            }
        }
    }
    Ok(scores)
}
