//! A rating that waited never replaces a newer one. What the listener saw is stored beside it, and
//! a song that has anything else by now keeps that. The listener hears of it once.

use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use sqlx::{SqliteConnection, SqlitePool};

use crate::db::now_unix;
use crate::error::CoreResult;
use crate::models::{OutboxMutation, OutboxRow};
use crate::refusals::REFUSED;

/// Marks a refused rating that is still to be told. Such a row is no mutation any more, so no
/// version of the app sends it.
pub(crate) const STAYS: &str = "rating_stays";

/// Stored beside a Keep or a heart: whether the listener saw the song with one star.
const ONE_STAR: &str = "one_star";

/// Why a rating that waited was not sent.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, uniffi::Enum)]
#[serde(rename_all = "snake_case")]
pub enum RatingRefusal {
    /// The song got a newer one.
    Newer,
    /// One star from an earlier version of the app, which did not store what it replaces. The song
    /// may be deleted for it.
    Unsure,
}

/// A rating that was not sent, to be told once.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct RefusedRating {
    pub song_id: String,
    pub title: String,
    /// What the listener asked for.
    pub rating: u8,
    /// What the song has.
    pub has: u8,
    pub reason: RatingRefusal,
}

#[derive(Deserialize)]
struct Queued {
    rating: u8,
    /// Any of these the song may have when the rating arrives. Empty: nobody knows, and it cannot
    /// cost a file. None: stored by an earlier version of the app.
    #[serde(default)]
    replaces: Option<Vec<u8>>,
    /// The server may have it although no answer came.
    #[serde(default)]
    asked: bool,
}

/// A rating that was not sent, as it waits to be told.
#[derive(Serialize, Deserialize)]
pub(crate) struct Stays {
    pub title: String,
    pub rating: u8,
    pub has: u8,
    pub reason: RatingRefusal,
}

/// The queued form of a rating, with what it replaces: what the listener `saw`, or what is stored
/// here. Read inside the transaction that changes the song. None for any other change.
pub(crate) async fn payload(
    conn: &mut SqliteConnection,
    mutation: &OutboxMutation,
    saw: Option<u8>,
) -> CoreResult<Option<String>> {
    let OutboxMutation::Rate {
        song_id,
        rating,
        discovery_track_id: pick,
    } = mutation
    else {
        return Ok(None);
    };
    let mut payload = serde_json::to_value(mutation)?;
    let shown = match saw {
        Some(saw) => Some(saw),
        None => stored(conn, song_id).await?,
    };
    let mut replaces = match waiting(conn, song_id, pick.as_deref()).await? {
        // Shown is only what waits. The song has what that one replaces, or got it already.
        Some(one) if shown.is_none_or(|shown| shown == one.rating) => {
            let Some(mut replaces) = one.replaces else {
                return Ok(None);
            };
            if one.asked && !replaces.is_empty() {
                replaces.push(one.rating);
            }
            replaces
        }
        _ => shown.into_iter().collect(),
    };
    // One star is never sent unseen, except to a pick, which is not deleted for its stars.
    if replaces.is_empty() && *rating == 1 && pick.is_none() {
        replaces.push(0);
    }
    // A Keep or a heart takes one star from a pick.
    if *rating != 1 && replaces.contains(&1) && was_pick(conn, song_id).await? {
        replaces.push(0);
    }
    payload["replaces"] = json!(replaces);
    Ok(Some(payload.to_string()))
}

async fn stored(conn: &mut SqliteConnection, song_id: &str) -> CoreResult<Option<u8>> {
    Ok(
        sqlx::query_scalar("SELECT user_rating FROM tracks WHERE id = ?")
            .bind(song_id)
            .fetch_optional(conn)
            .await?,
    )
}

/// The rating of the song that the server does not have yet.
async fn waiting(
    conn: &mut SqliteConnection,
    song_id: &str,
    pick: Option<&str>,
) -> CoreResult<Option<Queued>> {
    let waiting: Option<String> = sqlx::query_scalar(
        "SELECT payload_json FROM mutation_outbox
         WHERE kind = 'rate' AND song_id = ?1 AND json_valid(payload_json)
           AND (?1 != '' OR json_extract(payload_json, '$.discovery_track_id') = ?2)
         ORDER BY seq DESC LIMIT 1",
    )
    .bind(song_id)
    .bind(pick)
    .fetch_optional(conn)
    .await?;
    Ok(waiting.and_then(|json| serde_json::from_str(&json).ok()))
}

/// The queued form of a Keep or a heart, with whether it was given to a song with one star. That
/// star goes with it, because the song could be deleted for it. Nothing is noted without a rating
/// to see.
pub(crate) async fn with_one_star(
    conn: &mut SqliteConnection,
    mutation: &OutboxMutation,
    payload: String,
) -> CoreResult<String> {
    let (OutboxMutation::Keep {
        song_id,
        discovery_track_id: pick,
        ..
    }
    | OutboxMutation::Star {
        song_id,
        starred: true,
        discovery_track_id: pick,
    }) = mutation
    else {
        return Ok(payload);
    };
    let waiting = waiting(conn, song_id, pick.as_deref()).await?;
    let mut seen = waiting
        .map(|one| one.rating)
        .into_iter()
        .chain(stored(conn, song_id).await?)
        .peekable();
    if seen.peek().is_none() {
        return Ok(payload);
    }
    let mut payload: Value = serde_json::from_str(&payload)?;
    payload[ONE_STAR] = json!(seen.any(|rating| rating == 1));
    Ok(payload.to_string())
}

/// Whether a Keep or a heart is known to be for a song without one star.
pub(crate) fn saw_no_one_star(row: &OutboxRow) -> bool {
    serde_json::from_str::<Value>(&row.payload_json).is_ok_and(|payload| payload[ONE_STAR] == false)
}

async fn was_pick(conn: &mut SqliteConnection, song_id: &str) -> CoreResult<bool> {
    Ok(
        sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM discovery_tracks WHERE song_id = ?)")
            .bind(song_id)
            .fetch_one(conn)
            .await?,
    )
}

/// What a queued rating may replace, as it is stored now. See [`Queued::replaces`].
pub(crate) async fn replaces(pool: &SqlitePool, row: &OutboxRow) -> CoreResult<Option<Vec<u8>>> {
    let json: String = sqlx::query_scalar("SELECT payload_json FROM mutation_outbox WHERE seq = ?")
        .bind(row.seq)
        .fetch_one(pool)
        .await?;
    Ok(serde_json::from_str::<Queued>(&json)?.replaces)
}

/// The server has the rating, so that is what a newer one replaces.
pub(crate) async fn delivered(pool: &SqlitePool, row: &OutboxRow, rating: u8) -> CoreResult<()> {
    let mut tx = pool.begin_with("BEGIN IMMEDIATE").await?;
    sqlx::query("DELETE FROM mutation_outbox WHERE seq = ?")
        .bind(row.seq)
        .execute(&mut *tx)
        .await?;
    sqlx::query(
        "UPDATE mutation_outbox SET payload_json = json_set(payload_json, '$.replaces', json_array(?))
         WHERE kind = 'rate' AND song_id = ? AND song_id != '' AND seq > ? AND json_valid(payload_json)",
    )
    .bind(rating)
    .bind(&row.song_id)
    .bind(row.seq)
    .execute(&mut *tx)
    .await?;
    tx.commit().await?;
    Ok(())
}

/// The song keeps the rating it has, and what waited is only told. Nothing is told if the
/// listener has rated the song again since.
pub(crate) async fn refuse(pool: &SqlitePool, row: &OutboxRow, stays: Stays) -> CoreResult<()> {
    let mut tx = pool.begin_with("BEGIN IMMEDIATE").await?;
    let rated_again: bool = sqlx::query_scalar(
        "SELECT EXISTS(SELECT 1 FROM mutation_outbox WHERE kind = 'rate' AND song_id = ? AND seq > ?)",
    )
    .bind(&row.song_id)
    .bind(row.seq)
    .fetch_one(&mut *tx)
    .await?;
    if rated_again {
        sqlx::query("DELETE FROM mutation_outbox WHERE seq = ?")
            .bind(row.seq)
            .execute(&mut *tx)
            .await?;
        tx.commit().await?;
        return Ok(());
    }
    sqlx::query("UPDATE tracks SET user_rating = ?, updated_at = ? WHERE id = ?")
        .bind(stays.has)
        .bind(now_unix())
        .bind(&row.song_id)
        .execute(&mut *tx)
        .await?;
    sqlx::query(
        "UPDATE mutation_outbox SET kind = ?, dead_letter = 1, next_retry_at = 0, payload_json = ? WHERE seq = ?",
    )
    .bind(REFUSED)
    .bind(json!({ STAYS: stays }).to_string())
    .bind(row.seq)
    .execute(&mut *tx)
    .await?;
    tx.commit().await?;
    Ok(())
}

/// The listener rates the song again, so what was refused before is no news any more.
pub(crate) async fn rated_again(conn: &mut SqliteConnection, song_id: &str) -> CoreResult<()> {
    sqlx::query(
        "DELETE FROM mutation_outbox
         WHERE kind = ? AND song_id = ? AND json_extract(payload_json, '$.' || ?) IS NOT NULL",
    )
    .bind(REFUSED)
    .bind(song_id)
    .bind(STAYS)
    .execute(conn)
    .await?;
    Ok(())
}

/// Its row, the song, the payload, and the title and the rating that the song has here.
type Untold = (i64, String, String, Option<String>, Option<u8>);

/// The ratings that were not sent since the last call.
pub(crate) async fn take_refused(pool: &SqlitePool) -> CoreResult<Vec<RefusedRating>> {
    let mut tx = pool.begin_with("BEGIN IMMEDIATE").await?;
    let rows: Vec<Untold> = sqlx::query_as(
        "SELECT o.seq, o.song_id, o.payload_json, t.title, t.user_rating
         FROM mutation_outbox o LEFT JOIN tracks t ON t.id = o.song_id
         WHERE o.kind = ? AND json_extract(o.payload_json, '$.' || ?) IS NOT NULL ORDER BY o.seq",
    )
    .bind(REFUSED)
    .bind(STAYS)
    .fetch_all(&mut *tx)
    .await?;
    let mut refused = Vec::with_capacity(rows.len());
    for (seq, song_id, payload, title, has) in rows {
        sqlx::query("DELETE FROM mutation_outbox WHERE seq = ?")
            .bind(seq)
            .execute(&mut *tx)
            .await?;
        let mut payload: Value = serde_json::from_str(&payload)?;
        let stays: Stays = serde_json::from_value(payload[STAYS].take())?;
        let title = title.unwrap_or(stays.title);
        if !title.is_empty() {
            refused.push(RefusedRating {
                song_id,
                title,
                rating: stays.rating,
                has: has.unwrap_or(stays.has),
                reason: stays.reason,
            });
        }
    }
    tx.commit().await?;
    Ok(refused)
}
