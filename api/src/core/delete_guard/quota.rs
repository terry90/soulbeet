//! What a connected app may delete: only through a grant of the user's own with deletion on
//! (D5), and at most DAILY_APP_DELETIONS tracks a day per user, all apps together (D4). Both are
//! read on the connection of the transaction that writes, never before it.

use crate::auth::UserId;
use crate::core::{database_failure, stored_time, utc_text};
use crate::oauth::grants::grant_app_in;
use shared::failure::{Failure, FailureCode, RetryAdvice, Stage, UserAction, UserActionCode};
use shared::navidrome::DAILY_APP_DELETIONS;
use sqlx::SqliteConnection;

/// The window the daily room counts, in seconds.
pub(crate) const DAY_SECS: i64 = 86_400;

/// Design 11.5: how a person lets this app manage library files (delete, move, re-tag): the
/// checkbox "Allow managing library files (delete, move, re-tag)".
pub(crate) fn enable_deletion() -> UserAction {
    UserAction::new(
        UserActionCode::EnableDeletion,
        "Allow managing library files for this app",
        "Settings > Account > Connected apps",
    )
}

/// The app may not manage library files: its switch is off, or its grant is gone or not the
/// caller's.
pub(crate) fn permission_not_granted() -> Failure {
    permission_not_granted_at(Stage::Delete)
}

/// Like `permission_not_granted`, reporting `stage` (`Delete`, `Move`, or `Retag`).
pub(crate) fn permission_not_granted_at(stage: Stage) -> Failure {
    Failure::new(
        FailureCode::PermissionNotGranted,
        stage,
        RetryAdvice::NeedsUser,
        "Managing library files (delete, move, re-tag) is turned off for this app",
    )
    .with_user_action(enable_deletion())
}

/// D4: `user`'s audit rows of origin mcp created after `now - DAY_SECS`, every app's. Ok(used)
/// when `wanted` more fit DAILY_APP_DELETIONS, else daily_limit with the time the
/// (used + wanted - limit)-th oldest of those rows leaves the window. More than the limit at once
/// never fits, so it is refused with more_than_a_day before anything is read.
pub(crate) async fn room_in(
    conn: &mut SqliteConnection,
    user: &UserId,
    wanted: u32,
    now: i64,
) -> Result<u32, Failure> {
    if wanted > DAILY_APP_DELETIONS {
        return Err(more_than_a_day(wanted));
    }
    let counted: Vec<i64> = sqlx::query_scalar(
        "SELECT CAST(strftime('%s', created_at) AS INTEGER) FROM deletion_reviews \
         WHERE user_id = ? AND origin = 'mcp' AND created_at > datetime(?, 'unixepoch') \
         ORDER BY created_at",
    )
    .bind(user.to_string())
    .bind(now - DAY_SECS)
    .fetch_all(conn)
    .await
    .map_err(|e| database_failure(Stage::Delete, e))?;
    let used = counted.len() as u32;
    if used + wanted <= DAILY_APP_DELETIONS {
        return Ok(used);
    }
    // wanted <= the limit, so over <= used: the over-th oldest row is counted.
    let over = (used + wanted - DAILY_APP_DELETIONS) as usize;
    let resets_at = stored_time(Stage::Delete, counted[over - 1] + DAY_SECS)?;
    Err(daily_limit(used, wanted, resets_at, now))
}

/// The day's room is used up: `used` app deletions in the last 24 hours, and room for `wanted`
/// more at `resets_at`.
pub(crate) fn daily_limit(
    used: u32,
    wanted: u32,
    resets_at: chrono::DateTime<chrono::Utc>,
    now: i64,
) -> Failure {
    Failure::new(
        FailureCode::DeleteDailyLimit,
        Stage::Delete,
        RetryAdvice::SameSourceLater,
        format!("At most {DAILY_APP_DELETIONS} tracks a day can be deleted through connected apps, and {used} were deleted in the last 24 hours. {wanted} more can be deleted from {}.", utc_text(resets_at)),
    )
    .with_retry_after((resets_at.timestamp() - now).clamp(1, i64::from(u32::MAX)) as u32)
}

/// `wanted` deletions at once, more than a day's room can ever hold.
fn more_than_a_day(wanted: u32) -> Failure {
    Failure::new(
        FailureCode::DeleteDailyLimit,
        Stage::Delete,
        RetryAdvice::NotRetryable,
        format!("At most {DAILY_APP_DELETIONS} tracks a day can be deleted through connected apps, fewer than the {wanted} asked at once."),
    )
}

/// D5: the host of grant `grant_id`'s app when the grant is `user`'s and allows deletion, else
/// permission_not_granted (no such grant: revoked, or replaced by a new authorization).
pub(crate) async fn deleting_app_in(
    conn: &mut SqliteConnection,
    user: &UserId,
    grant_id: &str,
) -> Result<String, Failure> {
    let grant = grant_app_in(conn, grant_id)
        .await
        .map_err(|e| database_failure(Stage::Delete, e))?;
    match grant {
        Some((owner, true, host)) if owner == user.to_string() => Ok(host),
        _ => Err(permission_not_granted()),
    }
}
