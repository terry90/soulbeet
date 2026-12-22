//! Hearts in the queue of changes: only the last press of a song waits to be sent, and a heart that
//! the server refuses goes back to what it was.

use serde::{Deserialize, Serialize};
use serde_json::Value;
use sqlx::{Row, Sqlite, SqlitePool, Transaction};

use crate::db::now_unix;
use crate::error::{CoreError, CoreResult};
use crate::models::{OutboxMutation, OutboxRow};

/// Why a heart went back.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, uniffi::Enum)]
#[serde(rename_all = "snake_case")]
pub enum HeartRefusal {
    /// The server does not have the song any more.
    Gone,
    /// The server did not accept the change.
    Refused,
    /// It could not be sent for so long that it was given up.
    Unsent,
}

impl HeartRefusal {
    pub(crate) fn of(err: &CoreError) -> Self {
        match err {
            CoreError::ServerHttp { status: 404, .. } | CoreError::Subsonic { code: 70, .. } => {
                Self::Gone
            }
            _ => Self::Refused,
        }
    }
}

/// A heart that went back, to be told once.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct RefusedHeart {
    pub song_id: String,
    pub title: String,
    /// What the listener asked for.
    pub starred: bool,
    pub reason: HeartRefusal,
}

/// The song before the first press that is still unsent. Kept inside the queued change, where older
/// versions of the app do not look.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
struct Before {
    starred: bool,
    starred_at: Option<i64>,
    discovery: bool,
}

#[derive(Debug, Deserialize)]
struct Queued {
    starred: bool,
    #[serde(default)]
    discovery_track_id: Option<String>,
    #[serde(default)]
    before: Option<Before>,
}

impl Queued {
    fn read(payload_json: &str) -> Option<Self> {
        serde_json::from_str(payload_json).ok()
    }

    /// It also takes the song out of Discovery, which a later press does not replace.
    fn keeps_a_discovery_song(&self) -> bool {
        self.starred
            && match &self.before {
                Some(before) => before.discovery,
                None => self.discovery_track_id.is_some(),
            }
    }
}

/// The queued form of a new press, and the queued presses it replaces.
pub(crate) async fn press(
    tx: &mut Transaction<'static, Sqlite>,
    mutation: &OutboxMutation,
) -> CoreResult<(String, Vec<i64>)> {
    let mut payload = serde_json::to_value(mutation)?;
    let OutboxMutation::Star {
        song_id,
        discovery_track_id,
        ..
    } = mutation
    else {
        return Ok((payload.to_string(), Vec::new()));
    };
    let waiting: Vec<(i64, bool, String)> = sqlx::query_as(
        "SELECT seq, dead_letter, payload_json FROM mutation_outbox
         WHERE kind = 'star' AND song_id = ? ORDER BY seq",
    )
    .bind(song_id)
    .fetch_all(&mut **tx)
    .await?;
    let replaced: Vec<(i64, bool, Queued)> = waiting
        .into_iter()
        .filter_map(|(seq, given_up, json)| Some((seq, given_up, Queued::read(&json)?)))
        .filter(|(_, _, queued)| !queued.keeps_a_discovery_song())
        .collect();
    // One that was given up went back already, and the song may have changed since.
    let before = match replaced.iter().find(|(_, given_up, _)| !given_up) {
        Some((_, _, first)) => first.before.clone().unwrap_or(Before {
            starred: !first.starred,
            ..Before::default()
        }),
        None => now(tx, song_id, discovery_track_id.as_deref()).await?,
    };
    payload["before"] = serde_json::to_value(before)?;
    Ok((
        payload.to_string(),
        replaced.into_iter().map(|(seq, ..)| seq).collect(),
    ))
}

async fn now(
    tx: &mut Transaction<'static, Sqlite>,
    song_id: &str,
    discovery_track_id: Option<&str>,
) -> CoreResult<Before> {
    let song: Option<(bool, Option<i64>)> =
        sqlx::query_as("SELECT starred, starred_at FROM tracks WHERE id = ?")
            .bind(song_id)
            .fetch_optional(&mut **tx)
            .await?;
    let discovery: bool = sqlx::query_scalar(
        "SELECT EXISTS(SELECT 1 FROM discovery_tracks
         WHERE (song_id = ? OR id = ?) AND LOWER(status) = 'pending')",
    )
    .bind(song_id)
    .bind(discovery_track_id)
    .fetch_one(&mut **tx)
    .await?;
    let (starred, starred_at) = song.unwrap_or_default();
    Ok(Before {
        starred,
        starred_at,
        discovery,
    })
}

pub(crate) async fn forget(
    tx: &mut Transaction<'static, Sqlite>,
    replaced: Vec<i64>,
) -> CoreResult<()> {
    for seq in replaced {
        sqlx::query("DELETE FROM mutation_outbox WHERE seq = ?")
            .bind(seq)
            .execute(&mut **tx)
            .await?;
    }
    Ok(())
}

/// Puts the song back to how it was before the refused press, unless it was pressed again since.
pub(crate) async fn refuse(
    pool: &SqlitePool,
    row: &OutboxRow,
    reason: HeartRefusal,
) -> CoreResult<()> {
    let Some(queued) = Queued::read(&row.payload_json) else {
        return Ok(());
    };
    let mut tx = pool.begin_with("BEGIN IMMEDIATE").await?;
    let pressed_again: bool = sqlx::query_scalar(
        "SELECT EXISTS(SELECT 1 FROM mutation_outbox
         WHERE kind = 'star' AND song_id = ? AND seq > ?)",
    )
    .bind(&row.song_id)
    .bind(row.seq)
    .fetch_one(&mut *tx)
    .await?;
    if pressed_again {
        return Ok(());
    }
    let before = queued.before.unwrap_or(Before {
        starred: !queued.starred,
        ..Before::default()
    });
    let at = now_unix();
    sqlx::query("UPDATE tracks SET starred = ?, starred_at = ?, updated_at = ? WHERE id = ?")
        .bind(before.starred)
        .bind(before.starred_at)
        .bind(at)
        .bind(&row.song_id)
        .execute(&mut *tx)
        .await?;
    if before.discovery {
        // A Keep of its own still holds.
        let back = sqlx::query(
            "UPDATE discovery_tracks SET status = 'pending', updated_at = ?1
             WHERE (song_id = ?2 OR id = ?3) AND status = 'promoted'
               AND NOT EXISTS (SELECT 1 FROM mutation_outbox WHERE kind = 'keep' AND song_id = ?2)",
        )
        .bind(at)
        .bind(&row.song_id)
        .bind(&queued.discovery_track_id)
        .execute(&mut *tx)
        .await?;
        if back.rows_affected() > 0 {
            sqlx::query("UPDATE tracks SET is_discovery = 1 WHERE id = ?")
                .bind(&row.song_id)
                .execute(&mut *tx)
                .await?;
        }
    }
    sqlx::query("UPDATE mutation_outbox SET payload_json = json_set(payload_json, '$.refused', ?) WHERE seq = ?")
        .bind(match reason {
            HeartRefusal::Gone => "gone",
            HeartRefusal::Refused => "refused",
            HeartRefusal::Unsent => "unsent",
        })
        .bind(row.seq)
        .execute(&mut *tx)
        .await?;
    tx.commit().await?;
    Ok(())
}

/// The hearts that went back since the last call.
pub(crate) async fn take_refused(pool: &SqlitePool) -> CoreResult<Vec<RefusedHeart>> {
    const UNTOLD: &str = "kind = 'star' AND dead_letter = 1 AND json_valid(payload_json)
         AND json_extract(payload_json, '$.refused') IS NOT NULL";
    let mut tx = pool.begin_with("BEGIN IMMEDIATE").await?;
    let rows = sqlx::query(&format!(
        "SELECT o.song_id, o.payload_json, COALESCE(t.title, '') AS title
         FROM mutation_outbox o LEFT JOIN tracks t ON t.id = o.song_id
         WHERE {UNTOLD} ORDER BY o.seq"
    ))
    .fetch_all(&mut *tx)
    .await?;
    if rows.is_empty() {
        return Ok(Vec::new());
    }
    sqlx::query(&format!(
        "UPDATE mutation_outbox SET payload_json = json_remove(payload_json, '$.refused') WHERE {UNTOLD}"
    ))
    .execute(&mut *tx)
    .await?;
    tx.commit().await?;
    let mut refused = Vec::new();
    for row in rows {
        let payload: Value = serde_json::from_str(row.try_get("payload_json")?)?;
        refused.push(RefusedHeart {
            song_id: row.try_get("song_id")?,
            title: row.try_get("title")?,
            starred: payload["starred"].as_bool().unwrap_or(true),
            reason: serde_json::from_value(payload["refused"].clone())
                .unwrap_or(HeartRefusal::Refused),
        });
    }
    // A song that left the library has no name to tell.
    refused.retain(|heart| !heart.title.is_empty());
    Ok(refused)
}
