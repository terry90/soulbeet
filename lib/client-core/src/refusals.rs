//! Keep and the heart change a song on this device before the server knows. If the server refuses,
//! the song goes back to what it was, and the app tells the listener once.

use serde::{Deserialize, Serialize};
use serde_json::Value;
use sqlx::{SqliteConnection, SqliteExecutor, SqlitePool};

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
    /// For the message, as a sync may take the song away before the listener is told.
    title: String,
    artist: String,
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

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
struct GivenBack {
    title: String,
    artist: String,
    kept: bool,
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
        OutboxMutation::Keep { discovery_track_id, .. }
        | OutboxMutation::Star { discovery_track_id, .. } => discovery_track_id.as_deref(),
        _ => None,
    }
}

/// Reads the song before the decision changes it, inside the transaction that does.
pub(crate) async fn before(
    conn: &mut SqliteConnection,
    mutation: &OutboxMutation,
) -> CoreResult<Before> {
    let song_id = mutation.song_id();
    let (title, artist) = names(&mut *conn, mutation).await?.unwrap_or_default();
    let mut before = Before { title, artist, ..Before::default() };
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

/// The server will not take this change. A Keep or a heart goes back in the same transaction.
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
    let song_id = mutation.song_id();
    // A heart also keeps a pick, or a song that this device does not have.
    let keeps_it = match &mutation {
        OutboxMutation::Star { starred, .. } => {
            *starred && (before.is_discovery || !before.picks.is_empty() || before.heart.is_none())
        }
        _ => true,
    };
    let superseded = hand_on(conn, seq, &mutation, &mut before).await?;

    let (title, artist) = names(&mut *conn, &mutation).await?.unwrap_or((before.title, before.artist));
    let mut given = GivenBack {
        title,
        artist,
        kept: keeps_it && !superseded.keep,
        ..GivenBack::default()
    };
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

    if let (OutboxMutation::Star { starred, .. }, false) = (&mutation, superseded.heart) {
        let mut old = !starred;
        if let Some(heart) = &before.heart {
            old = heart.starred;
            let (starred, starred_at) = heart.wrote;
            sqlx::query(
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
            .await?;
        }
        // Without the song here only the app that shows it can turn the heart back.
        let now = heart(&mut *conn, song_id).await?;
        given.starred = (old != *starred && now.is_none_or(|(now, _)| now == old)).then_some(old);
    }

    if !given.kept && given.starred.is_none() {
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

/// Which part of a decision a later one has taken over.
struct Superseded {
    keep: bool,
    heart: bool,
}

/// A later decision about the song wins. If it is still on its way, what the song was before is
/// handed to it, for the case that it is refused as well.
async fn hand_on(
    conn: &mut SqliteConnection,
    seq: i64,
    mutation: &OutboxMutation,
    before: &mut Before,
) -> CoreResult<Superseded> {
    let song_id = mutation.song_id();
    let dropped: bool = sqlx::query_scalar(
        "SELECT EXISTS(SELECT 1 FROM discovery_tracks
             WHERE (song_id = ?1 OR id = ?2) AND LOWER(TRIM(status)) IN ('removing', 'removed'))",
    )
    .bind(song_id)
    .bind(pick_id(mutation))
    .fetch_one(&mut *conn)
    .await?;
    let mut superseded = Superseded { keep: dropped, heart: dropped };
    let later: Vec<(i64, String)> = sqlx::query_as(
        "SELECT seq, payload_json FROM mutation_outbox
         WHERE song_id = ? AND seq > ? AND dead_letter = 0 ORDER BY seq",
    )
    .bind(song_id)
    .bind(seq)
    .fetch_all(&mut *conn)
    .await?;
    for (seq, payload) in later {
        let Ok(mut payload) = serde_json::from_str::<Value>(&payload) else {
            continue;
        };
        let Ok(mutation) = OutboxMutation::deserialize(&payload) else {
            continue;
        };
        if matches!(mutation, OutboxMutation::Drop { .. }) {
            superseded = Superseded { keep: true, heart: true };
        }
        // Stars, a Drop and a play are never given back, so they carry nothing.
        if !can_be_given_back(&mutation) {
            continue;
        }
        let mut next = read::<Before>(&payload, BEFORE).unwrap_or_default();
        if keeps(&mutation) {
            superseded.keep = true;
            next.picks.append(&mut before.picks);
            next.is_discovery |= std::mem::take(&mut before.is_discovery);
        }
        if matches!(mutation, OutboxMutation::Star { .. }) {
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

/// The listener decides again about a song, so an earlier refusal is no news any more.
pub(crate) async fn decided_again(
    conn: &mut SqliteConnection,
    mutation: &OutboxMutation,
) -> CoreResult<()> {
    if !can_be_given_back(mutation) && !matches!(mutation, OutboxMutation::Drop { .. }) {
        return Ok(());
    }
    let untold: Vec<(i64, String)> = sqlx::query_as(
        "SELECT seq, payload_json FROM mutation_outbox WHERE song_id = ? AND dead_letter = 1 AND kind = ?",
    )
    .bind(mutation.song_id())
    .bind(REFUSED)
    .fetch_all(&mut *conn)
    .await?;
    for (seq, payload) in untold {
        // Taking the heart away says nothing about a Keep.
        if let (OutboxMutation::Star { starred: false, .. }, Ok(mut payload)) =
            (mutation, serde_json::from_str::<Value>(&payload))
        {
            let mut given = read::<GivenBack>(&payload, GIVEN_BACK).unwrap_or_default();
            if given.kept {
                given.starred = None;
                payload[GIVEN_BACK] = serde_json::to_value(given)?;
                write_payload(&mut *conn, seq, &payload).await?;
                continue;
            }
        }
        sqlx::query("DELETE FROM mutation_outbox WHERE seq = ?")
            .bind(seq)
            .execute(&mut *conn)
            .await?;
    }
    Ok(())
}

/// The refused decisions that nobody was told about yet, each song once.
pub(crate) async fn take(pool: &SqlitePool) -> CoreResult<Vec<RefusedDecision>> {
    let mut tx = pool.begin_with("BEGIN IMMEDIATE").await?;
    let rows: Vec<(i64, String)> = sqlx::query_as(
        "SELECT seq, payload_json FROM mutation_outbox WHERE dead_letter = 1 AND kind = ? ORDER BY seq",
    )
    .bind(REFUSED)
    .fetch_all(&mut *tx)
    .await?;
    let mut refused: Vec<RefusedDecision> = Vec::with_capacity(rows.len());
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
        let one = as_it_is_now(&mut tx, &mutation, given).await?;
        match refused.iter_mut().find(|other| other.song_id == one.song_id) {
            Some(other) => {
                other.kept |= one.kept;
                other.waits_again |= one.waits_again;
                other.starred = one.starred.or(other.starred);
            }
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
    .fetch_one(&mut *conn)
    .await?;
    let starred = heart(conn, song_id).await?.map(|(starred, _)| starred);
    Ok(RefusedDecision {
        song_id: song_id.to_string(),
        discovery_track_id: pick_id(mutation).map(str::to_string),
        title: given.title,
        artist: given.artist,
        kept: given.kept,
        waits_again: given.waits_again && waits,
        starred: given.starred.filter(|old| starred.is_none_or(|now| now == *old)),
    })
}
