//! A Keep changes a song on this device before the server knows. If the server refuses, the song
//! waits for its decision again, and the app tells the listener once. Hearts have their own rule,
//! see `hearts`.

use serde::{Deserialize, Serialize};
use serde_json::Value;
use sqlx::{SqliteConnection, SqliteExecutor, SqlitePool};

use crate::db::now_unix;
use crate::error::CoreResult;
use crate::hearts;
use crate::models::{OutboxMutation, OutboxRow, RefusedDecision};
use crate::ratings;

/// The kind of a row whose song was given back and whose message is still to be told.
pub(crate) const REFUSED: &str = "refused";

const BEFORE: &str = "before";
const GIVEN_BACK: &str = "given_back";

/// What a Keep changes, stored beside it. Rows of older versions have none and stay as they are.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
struct Before {
    /// For the message, as a sync may take the song away before the listener is told.
    title: String,
    artist: String,
    /// The Discovery entries of the song that waited for their decision.
    picks: Vec<String>,
    is_discovery: bool,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
struct GivenBack {
    title: String,
    artist: String,
    waits_again: bool,
}

pub(crate) fn can_be_given_back(mutation: &OutboxMutation) -> bool {
    matches!(mutation, OutboxMutation::Keep { .. })
}

/// Title and artist.
async fn names(
    conn: &mut SqliteConnection,
    mutation: &OutboxMutation,
) -> CoreResult<Option<(String, String)>> {
    Ok(sqlx::query_as(
        "SELECT title, artist_name FROM tracks WHERE id = ?1
         UNION ALL SELECT title, artist FROM discovery_tracks WHERE id = ?2 OR song_id = ?1 LIMIT 1",
    )
    .bind(mutation.song_id())
    .bind(pick_id(mutation))
    .fetch_optional(conn)
    .await?)
}

fn pick_id(mutation: &OutboxMutation) -> Option<&str> {
    match mutation {
        OutboxMutation::Keep { discovery_track_id, .. } => discovery_track_id.as_deref(),
        _ => None,
    }
}

/// The queued form of a Keep, with what the song is before it. Read inside the transaction that
/// changes the song.
pub(crate) async fn payload(
    conn: &mut SqliteConnection,
    mutation: &OutboxMutation,
) -> CoreResult<Option<String>> {
    if !can_be_given_back(mutation) {
        return Ok(None);
    }
    let song_id = mutation.song_id();
    let (title, artist) = names(&mut *conn, mutation).await?.unwrap_or_default();
    // The same entries that the decision promotes.
    let picks = sqlx::query_scalar(
        "SELECT id FROM discovery_tracks
         WHERE LOWER(TRIM(status)) = 'pending' AND CASE WHEN ?1 IS NULL THEN song_id = ?2 ELSE id = ?1 END",
    )
    .bind(pick_id(mutation))
    .bind(song_id)
    .fetch_all(&mut *conn)
    .await?;
    let is_discovery =
        sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM tracks WHERE id = ? AND is_discovery = 1)")
            .bind(song_id)
            .fetch_one(conn)
            .await?;
    let mut payload = serde_json::to_value(mutation)?;
    payload[BEFORE] = serde_json::to_value(Before { title, artist, picks, is_discovery })?;
    Ok(Some(payload.to_string()))
}

async fn write_payload(conn: &mut SqliteConnection, seq: i64, payload: &Value) -> CoreResult<()> {
    sqlx::query("UPDATE mutation_outbox SET payload_json = ? WHERE seq = ?")
        .bind(payload.to_string())
        .bind(seq)
        .execute(conn)
        .await?;
    Ok(())
}

async fn forget(conn: &mut SqliteConnection, seq: i64) -> CoreResult<()> {
    sqlx::query("DELETE FROM mutation_outbox WHERE seq = ?")
        .bind(seq)
        .execute(conn)
        .await?;
    Ok(())
}

fn read<T: for<'a> Deserialize<'a>>(payload: &Value, key: &str) -> Option<T> {
    T::deserialize(payload.get(key)?).ok()
}

/// A failed change: it is sent again only when the listener asks for it.
pub(crate) async fn fail<'e>(
    db: impl SqliteExecutor<'e>,
    row: &OutboxRow,
    error: &str,
) -> CoreResult<()> {
    sqlx::query(
        "UPDATE mutation_outbox SET dead_letter = 1, attempts = ?, last_error = ?, next_retry_at = 0
         WHERE seq = ?",
    )
    .bind(row.attempts.saturating_add(1).max(1))
    .bind(error)
    .bind(row.seq)
    .execute(db)
    .await?;
    Ok(())
}

/// The server will not take this Keep. The song goes back in the same transaction.
pub(crate) async fn refuse(pool: &SqlitePool, row: &OutboxRow, error: &str) -> CoreResult<()> {
    let mut tx = pool.begin_with("BEGIN IMMEDIATE").await?;
    fail(&mut *tx, row, error).await?;
    give_back(&mut tx, row.seq).await?;
    tx.commit().await?;
    Ok(())
}

async fn give_back(conn: &mut SqliteConnection, seq: i64) -> CoreResult<()> {
    // An earlier refusal may have handed its part to this row since the drain read it.
    let payload: String = sqlx::query_scalar("SELECT payload_json FROM mutation_outbox WHERE seq = ?")
        .bind(seq)
        .fetch_one(&mut *conn)
        .await?;
    let Ok(mut payload) = serde_json::from_str::<Value>(&payload) else {
        return Ok(());
    };
    let (Some(mut before), Ok(mutation)) = (
        read::<Before>(&payload, BEFORE),
        OutboxMutation::deserialize(&payload),
    ) else {
        return Ok(());
    };
    if !can_be_given_back(&mutation) {
        return Ok(());
    }
    if hand_on(conn, seq, &mutation, &mut before).await? {
        return forget(conn, seq).await;
    }

    let (title, artist) = names(&mut *conn, &mutation).await?.unwrap_or((before.title, before.artist));
    let mut waiting = 0;
    for pick in &before.picks {
        waiting += sqlx::query(
            "UPDATE discovery_tracks SET status = 'pending', updated_at = ?
             WHERE id = ? AND LOWER(TRIM(status)) = 'promoted'",
        )
        .bind(now_unix())
        .bind(pick)
        .execute(&mut *conn)
        .await?
        .rows_affected();
    }
    if before.is_discovery && (waiting > 0 || before.picks.is_empty()) {
        waiting += sqlx::query("UPDATE tracks SET is_discovery = 1, updated_at = ? WHERE id = ?")
            .bind(now_unix())
            .bind(mutation.song_id())
            .execute(&mut *conn)
            .await?
            .rows_affected();
    }
    // Its heart was refused as well, and that says it all.
    let told_with_its_heart = sqlx::query_scalar(
        "SELECT EXISTS(SELECT 1 FROM mutation_outbox WHERE kind = 'star' AND song_id = ? AND dead_letter = 1
             AND json_valid(payload_json) AND json_extract(payload_json, '$.refused') IS NOT NULL)",
    )
    .bind(mutation.song_id())
    .fetch_one(&mut *conn)
    .await?;
    if told_with_its_heart {
        return forget(conn, seq).await;
    }
    payload[GIVEN_BACK] = serde_json::to_value(GivenBack {
        title,
        artist,
        waits_again: waiting > 0,
    })?;
    write_payload(&mut *conn, seq, &payload).await?;
    sqlx::query("UPDATE mutation_outbox SET kind = ? WHERE seq = ?")
        .bind(REFUSED)
        .bind(seq)
        .execute(conn)
        .await?;
    Ok(())
}

/// Whether a later decision about the song wins. If that one is still on its way, what the song was
/// before is handed to it, for the case that it is refused as well.
async fn hand_on(
    conn: &mut SqliteConnection,
    seq: i64,
    mutation: &OutboxMutation,
    before: &mut Before,
) -> CoreResult<bool> {
    let song_id = mutation.song_id();
    let mut superseded: bool = sqlx::query_scalar(
        "SELECT EXISTS(SELECT 1 FROM discovery_tracks
             WHERE (song_id = ?1 OR id = ?2) AND LOWER(TRIM(status)) IN ('removing', 'removed'))",
    )
    .bind(song_id)
    .bind(pick_id(mutation))
    .fetch_one(&mut *conn)
    .await?;
    let later: Vec<(i64, String)> = sqlx::query_as(
        "SELECT seq, payload_json FROM mutation_outbox
         WHERE song_id = ? AND seq > ? AND dead_letter = 0 ORDER BY seq",
    )
    .bind(song_id)
    .bind(seq)
    .fetch_all(&mut *conn)
    .await?;
    for (seq, payload) in later {
        match serde_json::from_str(&payload) {
            Ok(OutboxMutation::Drop { .. }) => superseded = true,
            Ok(OutboxMutation::Star { starred: true, .. }) => {
                superseded = true;
                if std::mem::take(&mut before.is_discovery) | !std::mem::take(&mut before.picks).is_empty() {
                    hearts::keeps_the_song(&mut *conn, seq, &payload, &before.title).await?;
                }
            }
            Ok(OutboxMutation::Keep { .. }) => {
                superseded = true;
                let picks = std::mem::take(&mut before.picks);
                keeps_the_song(&mut *conn, seq, &payload, picks, std::mem::take(&mut before.is_discovery)).await?;
            }
            _ => {}
        }
    }
    Ok(superseded)
}

/// What came before this Keep did not take place, so this one takes the song out of Discovery.
async fn keeps_the_song(
    conn: &mut SqliteConnection,
    seq: i64,
    payload: &str,
    mut picks: Vec<String>,
    is_discovery: bool,
) -> CoreResult<()> {
    let mut payload: Value = serde_json::from_str(payload)?;
    let mut before = read::<Before>(&payload, BEFORE).unwrap_or_default();
    before.picks.append(&mut picks);
    before.is_discovery |= is_discovery;
    payload[BEFORE] = serde_json::to_value(before)?;
    write_payload(conn, seq, &payload).await
}

/// A Keep of the song still holds, sent or not. It takes over what a refused heart had kept.
pub(crate) async fn holds(
    conn: &mut SqliteConnection,
    song_id: &str,
    discovery_track_id: Option<&str>,
) -> CoreResult<bool> {
    let keep: Option<(i64, String)> = sqlx::query_as(
        "SELECT seq, payload_json FROM mutation_outbox
         WHERE kind = 'keep' AND song_id = ? AND json_valid(payload_json) ORDER BY seq LIMIT 1",
    )
    .bind(song_id)
    .fetch_optional(&mut *conn)
    .await?;
    let Some((seq, payload)) = keep else {
        return Ok(false);
    };
    let picks = sqlx::query_scalar(
        "SELECT id FROM discovery_tracks WHERE (song_id = ?1 OR id = ?2) AND status = 'promoted'",
    )
    .bind(song_id)
    .bind(discovery_track_id)
    .fetch_all(&mut *conn)
    .await?;
    keeps_the_song(conn, seq, &payload, picks, true).await?;
    Ok(true)
}

/// The listener decides again about a song, so an earlier refusal is no news any more. Taking the
/// heart away says nothing about a Keep.
pub(crate) async fn decided_again(
    conn: &mut SqliteConnection,
    mutation: &OutboxMutation,
) -> CoreResult<()> {
    if !matches!(
        mutation,
        OutboxMutation::Keep { .. }
            | OutboxMutation::Star { starred: true, .. }
            | OutboxMutation::Drop { .. }
    ) {
        return Ok(());
    }
    sqlx::query(
        "DELETE FROM mutation_outbox WHERE song_id = ? AND dead_letter = 1 AND kind = ?
             AND json_extract(payload_json, '$.' || ?) IS NULL",
    )
    .bind(mutation.song_id())
    .bind(REFUSED)
    .bind(ratings::STAYS)
    .execute(conn)
    .await?;
    Ok(())
}

/// The refused decisions that nobody was told about yet, each song once.
pub(crate) async fn take(pool: &SqlitePool) -> CoreResult<Vec<RefusedDecision>> {
    let mut tx = pool.begin_with("BEGIN IMMEDIATE").await?;
    let rows: Vec<(i64, String)> = sqlx::query_as(
        "SELECT seq, payload_json FROM mutation_outbox WHERE dead_letter = 1 AND kind = ?
             AND json_extract(payload_json, '$.' || ?) IS NULL ORDER BY seq",
    )
    .bind(REFUSED)
    .bind(ratings::STAYS)
    .fetch_all(&mut *tx)
    .await?;
    let mut refused: Vec<RefusedDecision> = Vec::with_capacity(rows.len());
    for (seq, payload) in rows {
        forget(&mut tx, seq).await?;
        let Ok(payload) = serde_json::from_str::<Value>(&payload) else {
            continue;
        };
        let Ok(mutation) = OutboxMutation::deserialize(&payload) else {
            continue;
        };
        let given = read::<GivenBack>(&payload, GIVEN_BACK).unwrap_or_default();
        let one = as_it_is_now(&mut tx, &mutation, given).await?;
        match refused.iter_mut().find(|other| other.song_id == one.song_id) {
            Some(other) => other.waits_again |= one.waits_again,
            None => refused.push(one),
        }
    }
    tx.commit().await?;
    Ok(refused)
}

/// A sync since then may have taken the song away or changed it. That is told all the same.
async fn as_it_is_now(
    conn: &mut SqliteConnection,
    mutation: &OutboxMutation,
    given: GivenBack,
) -> CoreResult<RefusedDecision> {
    let song_id = mutation.song_id();
    let waits: bool = sqlx::query_scalar(
        "SELECT EXISTS(SELECT 1 FROM tracks WHERE id = ?1 AND is_discovery = 1)
             OR EXISTS(SELECT 1 FROM discovery_tracks
                 WHERE (song_id = ?1 OR id = ?2) AND LOWER(TRIM(status)) = 'pending')",
    )
    .bind(song_id)
    .bind(pick_id(mutation))
    .fetch_one(conn)
    .await?;
    Ok(RefusedDecision {
        song_id: song_id.to_string(),
        discovery_track_id: pick_id(mutation).map(str::to_string),
        title: given.title,
        artist: given.artist,
        waits_again: given.waits_again && waits,
    })
}
