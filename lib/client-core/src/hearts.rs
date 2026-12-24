//! Hearts in the queue of changes: only the last press of a song waits to be sent, and a heart that
//! the server refuses goes back to what it was.

use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use serde::{Deserialize, Serialize};
use serde_json::Value;
use sqlx::{Row, Sqlite, SqliteConnection, SqlitePool, Transaction};

use crate::db::now_unix;
use crate::error::{CoreError, CoreResult};
use crate::models::{OutboxMutation, OutboxRow};
use crate::outbox::refusal_of;
use crate::refusals;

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
        let gone = match err {
            CoreError::Subsonic { code: 70, .. } => true,
            CoreError::ServerHttp { body, .. } => refusal_of(body).is_some_and(|refusal| {
                refusal.code == "unknown_handle"
                    || (refusal.cause).is_some_and(|cause| {
                        cause.service == "navidrome" && cause.status == Some(70)
                    })
            }),
            _ => false,
        };
        if gone {
            Self::Gone
        } else {
            Self::Refused
        }
    }
}

/// A heart that went back, to be told once.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct RefusedHeart {
    pub song_id: String,
    pub title: String,
    /// What the listener asked for. The song shows the opposite again.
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
    /// Of a Discovery song, for the message: a sync may take it away before the listener is told.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    title: String,
}

#[derive(Debug, Deserialize)]
struct Queued {
    starred: bool,
    #[serde(default)]
    discovery_track_id: Option<String>,
    #[serde(default)]
    before: Option<Before>,
    /// The server may have it, or a press that this one replaced, although no answer came.
    #[serde(default)]
    asked: bool,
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

/// The queued form of a new press, and the queued presses it replaces. None when the press only
/// takes back what was never sent: the song is as it was then, with its date.
pub(crate) async fn press(
    tx: &mut Transaction<'static, Sqlite>,
    mutation: &OutboxMutation,
) -> CoreResult<Option<(String, Vec<i64>)>> {
    let mut payload = serde_json::to_value(mutation)?;
    let OutboxMutation::Star {
        song_id,
        starred,
        discovery_track_id,
    } = mutation
    else {
        return Ok(Some((payload.to_string(), Vec::new())));
    };
    let waiting: Vec<(i64, bool, bool, String)> = sqlx::query_as(
        "SELECT seq, dead_letter, attempts > 0, payload_json FROM mutation_outbox
         WHERE kind = 'star' AND song_id = ? ORDER BY seq",
    )
    .bind(song_id)
    .fetch_all(&mut **tx)
    .await?;
    let mut replaced = Vec::new();
    let mut first = None;
    let mut asked = false;
    for (seq, given_up, tried, json) in waiting {
        let Some(queued) = Queued::read(&json) else {
            continue;
        };
        if !given_up && queued.keeps_a_discovery_song() {
            continue;
        }
        replaced.push(seq);
        // One that was given up went back already, and the song may have changed since.
        if !given_up {
            asked |= tried || queued.asked;
            first.get_or_insert(queued);
        }
    }
    let before = match first {
        Some(Queued {
            before: Some(before),
            ..
        }) => {
            if before.starred == *starred && !asked {
                show(tx, song_id, &before).await?;
                forget(tx, replaced).await?;
                return Ok(None);
            }
            before
        }
        Some(first) => Before {
            starred: !first.starred,
            ..Before::default()
        },
        None => now(tx, song_id, discovery_track_id.as_deref()).await?,
    };
    payload["before"] = serde_json::to_value(before)?;
    if asked {
        payload["asked"] = true.into();
    }
    Ok(Some((payload.to_string(), replaced)))
}

async fn show(conn: &mut SqliteConnection, song_id: &str, song: &Before) -> CoreResult<()> {
    sqlx::query("UPDATE tracks SET starred = ?, starred_at = ?, updated_at = ? WHERE id = ?")
        .bind(song.starred)
        .bind(song.starred_at)
        .bind(now_unix())
        .bind(song_id)
        .execute(conn)
        .await?;
    Ok(())
}

/// Says that the server gets to know about this press now. False when it was replaced meanwhile.
pub(crate) async fn ask(pool: &SqlitePool, row: &OutboxRow) -> CoreResult<bool> {
    let asked = sqlx::query(
        "UPDATE mutation_outbox SET payload_json = json_set(payload_json, '$.asked', json('true'))
         WHERE seq = ?",
    )
    .bind(row.seq)
    .execute(pool)
    .await?;
    Ok(asked.rows_affected() > 0)
}

/// Lets a press go out that waited for Undo.
pub(crate) async fn release(pool: &SqlitePool, song_id: &str) -> CoreResult<()> {
    sqlx::query(
        "UPDATE mutation_outbox SET next_retry_at = 0
         WHERE kind = 'star' AND song_id = ? AND dead_letter = 0 AND attempts = 0",
    )
    .bind(song_id)
    .execute(pool)
    .await?;
    Ok(())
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
    let pick: Option<String> = sqlx::query_scalar(
        "SELECT title FROM discovery_tracks
         WHERE (song_id = ? OR id = ?) AND LOWER(status) = 'pending' LIMIT 1",
    )
    .bind(song_id)
    .bind(discovery_track_id)
    .fetch_optional(&mut **tx)
    .await?;
    let (starred, starred_at) = song.unwrap_or_default();
    Ok(Before {
        starred,
        starred_at,
        discovery: pick.is_some(),
        title: pick.unwrap_or_default(),
    })
}

/// The Keep before this press was refused, so this one takes the song out of Discovery.
pub(crate) async fn keeps_the_song(
    conn: &mut SqliteConnection,
    seq: i64,
    payload_json: &str,
    title: &str,
) -> CoreResult<()> {
    let Some(queued) = Queued::read(payload_json) else {
        return Ok(());
    };
    let before = Before {
        discovery: true,
        title: title.to_string(),
        ..queued.before.unwrap_or(Before {
            starred: !queued.starred,
            ..Before::default()
        })
    };
    sqlx::query(
        "UPDATE mutation_outbox SET payload_json = json_set(payload_json, '$.before', json(?))
         WHERE seq = ?",
    )
    .bind(serde_json::to_string(&before)?)
    .bind(seq)
    .execute(conn)
    .await?;
    Ok(())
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

/// Gives a press up and puts the song back to how it was before. Of a song that was pressed again
/// since, only the place in Discovery goes back.
pub(crate) async fn give_up(
    pool: &SqlitePool,
    row: &OutboxRow,
    reason: HeartRefusal,
    error: &str,
) -> CoreResult<()> {
    let mut tx = pool.begin_with("BEGIN IMMEDIATE").await?;
    // Not the copy in `row`: the press before this one may have been given up since it was read, and
    // one that was replaced has nothing to give up any more.
    let payload: Option<String> =
        sqlx::query_scalar("SELECT payload_json FROM mutation_outbox WHERE seq = ?")
            .bind(row.seq)
            .fetch_optional(&mut *tx)
            .await?;
    let Some(queued) = payload.as_deref().and_then(Queued::read) else {
        return Ok(());
    };
    let before = queued.before.unwrap_or(Before {
        starred: !queued.starred,
        ..Before::default()
    });
    let next: Option<(i64, bool)> = sqlx::query_as(
        "SELECT seq, json_extract(payload_json, '$.starred') FROM mutation_outbox
         WHERE kind = 'star' AND song_id = ? AND seq > ? AND json_valid(payload_json)
         ORDER BY seq LIMIT 1",
    )
    .bind(&row.song_id)
    .bind(row.seq)
    .fetch_optional(&mut *tx)
    .await?;
    let keeps_it_too = next.is_some_and(|(_, starred)| starred);
    if before.discovery && !keeps_it_too {
        back_to_discovery(&mut tx, &row.song_id, queued.discovery_track_id.as_deref()).await?;
    }
    if let Some((next, _)) = next {
        // It never took place, so the next press goes back to what was before this one.
        sqlx::query(
            "UPDATE mutation_outbox SET payload_json = json_set(payload_json, '$.before', json(?))
             WHERE seq = ?",
        )
        .bind(serde_json::to_string(&before)?)
        .bind(next)
        .execute(&mut *tx)
        .await?;
        forget(&mut tx, vec![row.seq]).await?;
        tx.commit().await?;
        return Ok(());
    }
    show(&mut tx, &row.song_id, &before).await?;
    sqlx::query(
        "UPDATE mutation_outbox SET dead_letter = 1, attempts = ?, last_error = ?, next_retry_at = 0,
             payload_json = json_set(payload_json, '$.refused', ?)
         WHERE seq = ?",
    )
    .bind(row.attempts.saturating_add(1).max(1))
    .bind(error)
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

async fn back_to_discovery(
    conn: &mut SqliteConnection,
    song_id: &str,
    discovery_track_id: Option<&str>,
) -> CoreResult<()> {
    if refusals::holds(&mut *conn, song_id, discovery_track_id).await? {
        return Ok(());
    }
    let at = now_unix();
    let back = sqlx::query(
        "UPDATE discovery_tracks SET status = 'pending', updated_at = ?1
         WHERE (song_id = ?2 OR id = ?3) AND status = 'promoted'",
    )
    .bind(at)
    .bind(song_id)
    .bind(discovery_track_id)
    .execute(&mut *conn)
    .await?;
    if back.rows_affected() > 0 {
        sqlx::query("UPDATE tracks SET is_discovery = 1 WHERE id = ?")
            .bind(song_id)
            .execute(&mut *conn)
            .await?;
    }
    Ok(())
}

/// The hearts that went back since the last call. Whoever still wants one presses it again.
pub(crate) async fn take_refused(pool: &SqlitePool) -> CoreResult<Vec<RefusedHeart>> {
    const UNTOLD: &str = "kind = 'star' AND dead_letter = 1 AND json_valid(payload_json)
         AND json_extract(payload_json, '$.refused') IS NOT NULL";
    let mut tx = pool.begin_with("BEGIN IMMEDIATE").await?;
    let rows = sqlx::query(&format!(
        "SELECT o.song_id, o.payload_json, COALESCE(t.title, CASE WHEN NOT EXISTS (
             SELECT 1 FROM discovery_tracks d
             WHERE (d.song_id = o.song_id OR d.id = json_extract(o.payload_json, '$.discovery_track_id'))
               AND LOWER(TRIM(d.status)) IN ('removing', 'removed')
         ) THEN json_extract(o.payload_json, '$.before.title') END, '') AS title
         FROM mutation_outbox o LEFT JOIN tracks t ON t.id = o.song_id
         WHERE {UNTOLD} ORDER BY o.seq"
    ))
    .fetch_all(&mut *tx)
    .await?;
    if rows.is_empty() {
        return Ok(Vec::new());
    }
    sqlx::query(&format!("DELETE FROM mutation_outbox WHERE {UNTOLD}"))
        .execute(&mut *tx)
        .await?;
    tx.commit().await?;
    let mut refused = Vec::new();
    for row in rows {
        let payload: Value = serde_json::from_str(row.try_get("payload_json")?)?;
        let starred = payload["starred"].as_bool().unwrap_or(true);
        let title: String = row.try_get("title")?;
        // A song that left the library or was dropped has no name to tell, and one that was as the last press
        // wants it before the first changed nothing.
        if title.is_empty() || payload["before"]["starred"] == starred {
            continue;
        }
        refused.push(RefusedHeart {
            song_id: row.try_get("song_id")?,
            title,
            starred,
            reason: serde_json::from_value(payload["refused"].clone())
                .unwrap_or(HeartRefusal::Refused),
        });
    }
    Ok(refused)
}

/// How many presses the server has taken, in `sync_cursor`. A mark with that number stays there for
/// every song that an answer from before its press may still name.
const DELIVERED: &str = "hearts_delivered";
const MARK: &str = "heart:";

/// The server has the heart: it no longer waits, and older answers cannot turn it back.
pub(crate) async fn delivered(pool: &SqlitePool, row: &OutboxRow) -> CoreResult<()> {
    const COUNT: &str = "INSERT INTO sync_cursor (key, value, updated_at) VALUES (?, '1', ?)
         ON CONFLICT(key) DO UPDATE SET value = value + 1, updated_at = excluded.updated_at
         RETURNING value";
    const PUT: &str = "INSERT INTO sync_cursor (key, value, updated_at) VALUES (?, ?, ?)
         ON CONFLICT(key) DO UPDATE SET value = excluded.value, updated_at = excluded.updated_at";
    let at = now_unix();
    let mut tx = pool.begin_with("BEGIN IMMEDIATE").await?;
    let count: String = sqlx::query_scalar(COUNT)
        .bind(DELIVERED)
        .bind(at)
        .fetch_one(&mut *tx)
        .await?;
    sqlx::query(PUT)
        .bind(format!("{MARK}{}", row.song_id))
        .bind(count)
        .bind(at)
        .execute(&mut *tx)
        .await?;
    forget(&mut tx, vec![row.seq]).await?;
    tx.commit().await?;
    Ok(())
}

/// Whether the heart of a song is newer here than what the server says about it: it waits to be
/// sent, or no sync has begun since the server took it.
pub(crate) async fn is_ahead(pool: &SqlitePool, song_id: &str) -> CoreResult<bool> {
    let ahead = sqlx::query_scalar(
        "SELECT EXISTS (SELECT 1 FROM mutation_outbox
             WHERE kind = 'star' AND song_id = ?1 AND dead_letter = 0)
         OR EXISTS (SELECT 1 FROM sync_cursor WHERE key = ?2)",
    )
    .bind(song_id)
    .bind(format!("{MARK}{song_id}"))
    .fetch_one(pool)
    .await?;
    Ok(ahead)
}

/// The reads of the library that are under way, each by how many presses the server had taken when
/// it began.
#[derive(Clone, Default)]
pub(crate) struct Reads(Arc<Mutex<Vec<i64>>>);

/// One read, from before its first request to after its last write.
pub(crate) struct Read {
    reads: Reads,
    began: i64,
}

impl Reads {
    fn list(&self) -> MutexGuard<'_, Vec<i64>> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// The answers from here on know every press taken so far, so a mark goes unless an older read
    /// still needs it.
    pub(crate) async fn begin(&self, pool: &SqlitePool) -> CoreResult<Read> {
        let mut tx = pool.begin_with("BEGIN IMMEDIATE").await?;
        let count: Option<String> =
            sqlx::query_scalar("SELECT value FROM sync_cursor WHERE key = ?")
                .bind(DELIVERED)
                .fetch_optional(&mut *tx)
                .await?;
        let began = count
            .and_then(|count| count.parse().ok())
            .unwrap_or_default();
        self.list().push(began);
        let read = Read {
            reads: self.clone(),
            began,
        };
        let oldest = self.list().iter().copied().min().unwrap_or(began);
        sqlx::query(
            "DELETE FROM sync_cursor WHERE key GLOB ? || '*' AND CAST(value AS INTEGER) <= ?",
        )
        .bind(MARK)
        .bind(oldest)
        .execute(&mut *tx)
        .await?;
        tx.commit().await?;
        Ok(read)
    }
}

impl Drop for Read {
    fn drop(&mut self) {
        let mut reads = self.reads.list();
        if let Some(at) = reads.iter().position(|began| *began == self.began) {
            reads.swap_remove(at);
        }
    }
}
