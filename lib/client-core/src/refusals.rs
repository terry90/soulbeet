//! Keep and the heart change a song on this device before the server knows. If the server refuses,
//! the song goes back to what it was, and the app tells the listener once.

use serde::{Deserialize, Serialize};
use serde_json::Value;
use sqlx::{SqliteConnection, SqlitePool};

use crate::db::now_unix;
use crate::error::CoreResult;
use crate::models::{OutboxMutation, OutboxRow, RefusedDecision};

/// The kind of a row whose song was given back and whose message is still to be told.
pub(crate) const REFUSED: &str = "refused";

const BEFORE: &str = "before";
const GIVEN_BACK: &str = "given_back";

/// What a decision changes, stored beside it. Rows of older versions have none and stay as they are.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub(crate) struct Before {
    /// The Discovery entries of the song that waited for their decision.
    picks: Vec<String>,
    is_discovery: bool,
    heart: Option<Heart>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
struct Heart {
    starred: bool,
    starred_at: Option<i64>,
    /// What the decision wrote. Anything else in the database is a later change.
    wrote: (bool, Option<i64>),
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
struct GivenBack {
    waits_again: bool,
    starred: Option<bool>,
}

pub(crate) fn can_be_given_back(mutation: &OutboxMutation) -> bool {
    matches!(mutation, OutboxMutation::Keep { .. } | OutboxMutation::Star { .. })
}

fn keeps(mutation: &OutboxMutation) -> bool {
    matches!(
        mutation,
        OutboxMutation::Keep { .. } | OutboxMutation::Star { starred: true, .. }
    )
}

async fn heart(conn: &mut SqliteConnection, song_id: &str) -> CoreResult<Option<(bool, Option<i64>)>> {
    Ok(sqlx::query_as("SELECT starred, starred_at FROM tracks WHERE id = ?")
        .bind(song_id)
        .fetch_optional(conn)
        .await?)
}

/// Reads the song before the decision changes it, inside the transaction that does.
pub(crate) async fn before(
    conn: &mut SqliteConnection,
    mutation: &OutboxMutation,
) -> CoreResult<Before> {
    let song_id = mutation.song_id();
    let mut before = Before::default();
    if let OutboxMutation::Star { .. } = mutation {
        before.heart = heart(&mut *conn, song_id).await?.map(|(starred, starred_at)| Heart {
            starred,
            starred_at,
            wrote: (starred, starred_at),
        });
    }
    if let OutboxMutation::Keep { discovery_track_id, .. }
    | OutboxMutation::Star { starred: true, discovery_track_id, .. } = mutation
    {
        // The same entries that the decision promotes.
        before.picks = sqlx::query_scalar(
            "SELECT id FROM discovery_tracks
             WHERE LOWER(TRIM(status)) = 'pending' AND CASE WHEN ?1 IS NULL THEN song_id = ?2 ELSE id = ?1 END",
        )
        .bind(discovery_track_id)
        .bind(song_id)
        .fetch_all(&mut *conn)
        .await?;
        before.is_discovery =
            sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM tracks WHERE id = ? AND is_discovery = 1)")
                .bind(song_id)
                .fetch_one(conn)
                .await?;
    }
    Ok(before)
}

/// Stores what the song was, after the decision has changed it.
pub(crate) async fn remember(
    conn: &mut SqliteConnection,
    seq: i64,
    mutation: &OutboxMutation,
    mut before: Before,
) -> CoreResult<()> {
    if let Some(remembered) = &mut before.heart {
        if let Some(wrote) = heart(&mut *conn, mutation.song_id()).await? {
            remembered.wrote = wrote;
        }
    }
    let mut payload = serde_json::to_value(mutation)?;
    payload[BEFORE] = serde_json::to_value(before)?;
    write_payload(conn, seq, &payload).await
}

async fn write_payload(conn: &mut SqliteConnection, seq: i64, payload: &Value) -> CoreResult<()> {
    sqlx::query("UPDATE mutation_outbox SET payload_json = ? WHERE seq = ?")
        .bind(payload.to_string())
        .bind(seq)
        .execute(conn)
        .await?;
    Ok(())
}

fn read<T: for<'a> Deserialize<'a>>(payload: &Value, key: &str) -> Option<T> {
    T::deserialize(payload.get(key)?).ok()
}

/// The server will not take this change. It is never sent again by itself, and what it changed here
/// goes back in the same transaction.
pub(crate) async fn refuse(
    pool: &SqlitePool,
    row: &OutboxRow,
    attempts: i64,
    error: &str,
) -> CoreResult<()> {
    let mut tx = pool.begin_with("BEGIN IMMEDIATE").await?;
    sqlx::query(
        "UPDATE mutation_outbox SET dead_letter = 1, attempts = ?, last_error = ?, next_retry_at = 0
         WHERE seq = ?",
    )
    .bind(attempts)
    .bind(error)
    .bind(row.seq)
    .execute(&mut *tx)
    .await?;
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
    let song_id = mutation.song_id();
    let knew_a_pick = before.is_discovery || !before.picks.is_empty();
    let superseded = hand_on(conn, seq, song_id, &mut before).await?;

    let mut given = GivenBack::default();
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
            .bind(song_id)
            .execute(&mut *conn)
            .await?
            .rows_affected();
    }
    given.waits_again = waiting > 0;

    match (&before.heart, &mutation) {
        (Some(heart), _) => {
            let (starred, starred_at) = heart.wrote;
            let changed = sqlx::query(
                "UPDATE tracks SET starred = ?, starred_at = ?, updated_at = ?
                 WHERE id = ? AND starred = ? AND starred_at IS ?",
            )
            .bind(heart.starred)
            .bind(heart.starred_at)
            .bind(now_unix())
            .bind(song_id)
            .bind(starred)
            .bind(starred_at)
            .execute(&mut *conn)
            .await?
            .rows_affected();
            if changed > 0 && heart.starred != starred {
                given.starred = Some(heart.starred);
            }
        }
        // This device does not have the song, so only the app that shows it can turn the heart back.
        (None, OutboxMutation::Star { starred, .. }) if !superseded.heart => {
            let known = heart(&mut *conn, song_id).await?;
            given.starred = known.is_none().then_some(!starred);
        }
        _ => {}
    }

    // A pick that no list here knows still has to be told. One that was dropped since has not.
    let unknown = keeps(&mutation) && !knew_a_pick && !superseded.keep;
    if given == GivenBack::default() && !unknown {
        sqlx::query("DELETE FROM mutation_outbox WHERE seq = ?")
            .bind(seq)
            .execute(conn)
            .await?;
        return Ok(());
    }
    payload[GIVEN_BACK] = serde_json::to_value(given)?;
    write_payload(&mut *conn, seq, &payload).await?;
    sqlx::query("UPDATE mutation_outbox SET kind = ? WHERE seq = ?")
        .bind(REFUSED)
        .bind(seq)
        .execute(conn)
        .await?;
    Ok(())
}

#[derive(Default)]
struct Superseded {
    keep: bool,
    heart: bool,
}

/// A later decision about the song is still on its way and wins. What the song was before is handed
/// to it, for the case that it is refused as well.
async fn hand_on(
    conn: &mut SqliteConnection,
    seq: i64,
    song_id: &str,
    before: &mut Before,
) -> CoreResult<Superseded> {
    let later: Vec<(i64, String)> = sqlx::query_as(
        "SELECT seq, payload_json FROM mutation_outbox
         WHERE song_id = ? AND seq > ? AND dead_letter = 0 ORDER BY seq",
    )
    .bind(song_id)
    .bind(seq)
    .fetch_all(&mut *conn)
    .await?;
    let mut superseded = Superseded::default();
    for (seq, payload) in later {
        let Ok(mut payload) = serde_json::from_str::<Value>(&payload) else {
            continue;
        };
        let Ok(mutation) = OutboxMutation::deserialize(&payload) else {
            continue;
        };
        let mut next = read::<Before>(&payload, BEFORE).unwrap_or_default();
        if !superseded.keep && keeps(&mutation) {
            superseded.keep = true;
            next.picks.append(&mut before.picks);
            next.is_discovery |= std::mem::take(&mut before.is_discovery);
        }
        if !superseded.heart && matches!(mutation, OutboxMutation::Star { .. }) {
            superseded.heart = true;
            if let (Some(old), Some(heart)) = (before.heart.take(), &mut next.heart) {
                (heart.starred, heart.starred_at) = (old.starred, old.starred_at);
            }
        }
        payload[BEFORE] = serde_json::to_value(next)?;
        write_payload(&mut *conn, seq, &payload).await?;
    }
    Ok(superseded)
}

/// The refused decisions that nobody was told about yet, each of them once.
pub(crate) async fn take(pool: &SqlitePool) -> CoreResult<Vec<RefusedDecision>> {
    let mut tx = pool.begin_with("BEGIN IMMEDIATE").await?;
    let rows: Vec<(i64, String)> = sqlx::query_as(
        "SELECT seq, payload_json FROM mutation_outbox WHERE dead_letter = 1 AND kind = ? ORDER BY seq",
    )
    .bind(REFUSED)
    .fetch_all(&mut *tx)
    .await?;
    let mut refused = Vec::with_capacity(rows.len());
    for (seq, payload) in rows {
        sqlx::query("DELETE FROM mutation_outbox WHERE seq = ?")
            .bind(seq)
            .execute(&mut *tx)
            .await?;
        let Ok(payload) = serde_json::from_str::<Value>(&payload) else {
            continue;
        };
        let Ok(mutation) = OutboxMutation::deserialize(&payload) else {
            continue;
        };
        let given = read::<GivenBack>(&payload, GIVEN_BACK).unwrap_or_default();
        refused.extend(still_true(&mut tx, &mutation, given).await?);
    }
    tx.commit().await?;
    Ok(refused)
}

/// What the listener decided again since then is not touched and not told.
async fn still_true(
    conn: &mut SqliteConnection,
    mutation: &OutboxMutation,
    given: GivenBack,
) -> CoreResult<Option<RefusedDecision>> {
    let song_id = mutation.song_id();
    let (OutboxMutation::Keep { discovery_track_id, .. }
    | OutboxMutation::Star { discovery_track_id, .. }) = mutation
    else {
        return Ok(None);
    };
    let waits: bool = sqlx::query_scalar(
        "SELECT EXISTS(SELECT 1 FROM tracks WHERE id = ?1 AND is_discovery = 1)
             OR EXISTS(SELECT 1 FROM discovery_tracks
                 WHERE (song_id = ?1 OR id = ?2) AND LOWER(TRIM(status)) = 'pending')",
    )
    .bind(song_id)
    .bind(discovery_track_id)
    .fetch_one(&mut *conn)
    .await?;
    let starred = heart(&mut *conn, song_id).await?.map(|(starred, _)| starred);
    let told = GivenBack {
        waits_again: given.waits_again && waits,
        starred: given.starred.filter(|old| starred.is_none_or(|now| now == *old)),
    };
    if told == GivenBack::default() && given != told {
        return Ok(None);
    }
    let (title, artist) = sqlx::query_as(
        "SELECT title, artist_name FROM tracks WHERE id = ?1
         UNION ALL SELECT title, artist FROM discovery_tracks WHERE id = ?2 OR song_id = ?1 LIMIT 1",
    )
    .bind(song_id)
    .bind(discovery_track_id)
    .fetch_optional(conn)
    .await?
    .unwrap_or_default();
    Ok(Some(RefusedDecision {
        song_id: song_id.to_string(),
        discovery_track_id: discovery_track_id.clone(),
        title,
        artist,
        waits_again: told.waits_again,
        starred: told.starred,
    }))
}
