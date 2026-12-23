//! Confirmed deletions the server did not carry out: the song comes back at once, the listener hears
//! why, and nothing tries it again.

use serde_json::Value;
use sqlx::{Row, Sqlite, SqlitePool, Transaction};

use crate::error::{CoreError, CoreResult};
use crate::hearts::HeartRefusal;
use crate::models::{OutboxMutation, OutboxRow};
use crate::outbox::{readmit_songs_tx, refusal_of};

/// Why a song is still there.
#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum DeletionRefusal {
    /// The server could not remove the file.
    NotRemoved,
    /// The server does not have the song any more.
    Gone,
    /// The server did not accept the change.
    Refused,
    /// The server failed so often that it was given up.
    Unsent,
}

/// A song that was not deleted, to be told once.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct RefusedDeletion {
    pub song_id: String,
    pub title: String,
    pub reason: DeletionRefusal,
}

const CONFIRMED: &str =
    "kind = 'drop' AND json_valid(payload_json) AND json_extract(payload_json, '$.confirm_delete')";

/// Whether the server tried to remove the file and could not.
pub(crate) fn failed(err: &CoreError) -> bool {
    matches!(err, CoreError::ServerHttp { body, .. }
        if refusal_of(body).is_some_and(|refusal| refusal.code == "delete_failed"))
}

/// The queued form of a confirmed deletion, with the title of the song that leaves the library here.
pub(crate) async fn payload(
    tx: &mut Transaction<'_, Sqlite>,
    mutation: &OutboxMutation,
) -> CoreResult<Option<String>> {
    let OutboxMutation::Drop {
        song_id,
        confirm_delete: true,
        ..
    } = mutation
    else {
        return Ok(None);
    };
    let title: Option<String> = sqlx::query_scalar("SELECT title FROM tracks WHERE id = ?")
        .bind(song_id)
        .fetch_optional(&mut **tx)
        .await?;
    let mut payload = serde_json::to_value(mutation)?;
    payload["title"] = title.into();
    Ok(Some(payload.to_string()))
}

/// Gives a confirmed deletion up and lets its song back in. False for any other change.
pub(crate) async fn give_up(
    pool: &SqlitePool,
    row: &OutboxRow,
    err: &CoreError,
    reason: HeartRefusal,
) -> CoreResult<bool> {
    let reason = match reason {
        _ if failed(err) => "not_removed",
        HeartRefusal::Gone => "gone",
        HeartRefusal::Refused => "refused",
        HeartRefusal::Unsent => "unsent",
    };
    let mut tx = pool.begin_with("BEGIN IMMEDIATE").await?;
    let given_up = sqlx::query(&format!(
        "UPDATE mutation_outbox SET dead_letter = 1, attempts = ?, last_error = ?, next_retry_at = 0,
             payload_json = json_set(payload_json, '$.refused', ?)
         WHERE seq = ? AND {CONFIRMED}"
    ))
    .bind(row.attempts.saturating_add(1).max(1))
    .bind(err.to_string())
    .bind(reason)
    .bind(row.seq)
    .execute(&mut *tx)
    .await?;
    if given_up.rows_affected() == 0 {
        return Ok(false);
    }
    readmit_songs_tx(&mut tx, std::slice::from_ref(&row.song_id)).await?;
    tx.commit().await?;
    Ok(true)
}

/// The songs that were not deleted since the last call.
pub(crate) async fn take_refused(pool: &SqlitePool) -> CoreResult<Vec<RefusedDeletion>> {
    let rows = sqlx::query(&format!(
        "DELETE FROM mutation_outbox WHERE dead_letter = 1 AND {CONFIRMED}
         RETURNING song_id, payload_json"
    ))
    .fetch_all(pool)
    .await?;
    let mut refused = Vec::new();
    for row in rows {
        let payload: Value = serde_json::from_str(row.try_get("payload_json")?)?;
        let Some(title) = payload["title"].as_str().filter(|title| !title.is_empty()) else {
            continue;
        };
        refused.push(RefusedDeletion {
            song_id: row.try_get("song_id")?,
            title: title.to_string(),
            reason: match payload["refused"].as_str() {
                Some("not_removed") => DeletionRefusal::NotRemoved,
                Some("gone") => DeletionRefusal::Gone,
                Some("unsent") => DeletionRefusal::Unsent,
                _ => DeletionRefusal::Refused,
            },
        });
    }
    Ok(refused)
}
