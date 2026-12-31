//! When the server looks for a new catalog and when it downloads one.

use std::sync::Arc;
use std::time::Duration;

use rand::Rng;
use serde::{Deserialize, Serialize};
use shared::failure::{Failure, RetryAdvice};
use soulbeet::local_catalog::manifest::Generation;
use tokio::time::Instant;

use super::download::Wanted;
use super::store::Kind;
use super::trouble::{Halt, Trouble};
use super::{blocking, lock, Catalog, Snapshot};
use crate::models::app_config::{keys, AppConfig};

pub(super) const DAY: Duration = Duration::from_secs(24 * 3600);
/// Spreads the looks of the servers over time, so that they do not all ask at once.
const JITTER: Duration = Duration::from_secs(2 * 3600);
/// Spreads the downloads of full catalogs, which are large, from when each server first sees one.
const FULL_SPREAD: Duration = Duration::from_secs(7 * 24 * 3600);
const ADDITIONS_SPREAD: Duration = DAY;
/// The longest wait before the first attempt after a failed one. It doubles with each more.
const FIRST_RETRY: Duration = Duration::from_secs(3600);

/// When a published catalog is installed.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub(super) struct Due {
    generation: Generation,
    /// Unix seconds.
    pub at: i64,
    /// Asked for by the administrator, so it goes on also when automatic updates are off.
    by_hand: bool,
}

/// Attempts that failed one after the other, and when the next one is.
#[derive(Default)]
pub(super) struct Retries {
    failed: u32,
    next: Option<Instant>,
}

#[cfg(test)]
impl Retries {
    pub(super) fn is_waiting(&self) -> bool {
        self.next.is_some()
    }

    pub(super) fn wait_only(&mut self, wait: Duration) {
        self.next = Some(Instant::now() + wait);
    }
}

impl Catalog {
    pub(super) async fn updates_itself(&self) -> Result<bool, Failure> {
        let saved = self.setting(keys::CATALOG_UPDATES_ITSELF).await?;
        Ok(saved.as_deref() != Some("false"))
    }

    pub(super) async fn update_daily(self: &Arc<Self>) {
        let checked_at = self.setting(keys::CATALOG_CHECKED_AT).await;
        let checked_at = checked_at.ok().flatten().and_then(|at| at.parse().ok());
        let first = until_next_check(checked_at, now());
        let mut next_look = Instant::now() + first + up_to(JITTER);
        // Its time came while the server was off.
        let is_late = (self.starts_at().await).is_some_and(|at| at <= now());
        if is_late && lock(&self.retries).next.is_none() {
            next_look = Instant::now();
        }
        let mut halts = self.halt.subscribe();
        loop {
            let next = (self.next_attempt().await).map_or(next_look, |next| next.min(next_look));
            tokio::select! {
                _ = halts.wait_for(|halt| *halt == Some(Halt::Closing)) => return,
                _ = self.replanned.notified() => continue,
                _ = tokio::time::sleep_until(next) => {}
            }
            self.retire_after_a_week().await;
            self.update().await;
            next_look = Instant::now() + DAY + up_to(JITTER);
        }
    }

    /// What comes before the next daily look: another attempt after a failed one, or the
    /// installation of what was found.
    async fn next_attempt(&self) -> Option<Instant> {
        let retry = lock(&self.retries).next;
        let starts_in = (self.starts_at().await)
            .and_then(|at| u64::try_from(at - now()).ok())
            .map(|seconds| Instant::now() + Duration::from_secs(seconds + 1));
        retry.into_iter().chain(starts_in).min()
    }

    /// One look at what is published, and its installation when that is due.
    pub(super) async fn update(self: &Arc<Self>) {
        lock(&self.retries).next = None;
        if !self.is_wanted().await {
            return;
        }
        let Ok(claim) = self.claim() else {
            return;
        };
        let news = match self.look().await {
            Ok(Some(news)) => news,
            Ok(None) | Err(Trouble::Halted(_)) => return,
            Err(trouble) => return self.record_failure(&trouble).await,
        };
        if self.is_refused(news[0].listed.generation).await {
            // Its failure stays in view.
            return;
        }
        let is_due = self.starts_at().await.is_some_and(|at| at <= now());
        if is_due {
            // One that does not fit is not tried. The offer says what is missing.
            if let Some((news, _)) = (self.next(news).await.ok()).filter(|(_, cost)| cost.fits()) {
                self.show_run(&news[0]);
                claim.install(news).await;
                return;
            }
        }
        // One that was cut off can still be dismissed or gone on with.
        let store = self.store.clone();
        if let Ok(false) = blocking(move || Ok(store.staged().is_some())).await {
            let _ = self.forget_download_failure().await;
        }
    }

    /// Whether it failed before or was gone back from, and nobody asked for it since.
    pub(super) async fn is_refused(&self, generation: Generation) -> bool {
        let refused = self.setting(keys::CATALOG_REFUSED).await.ok().flatten();
        let asked_for = |due: Due| due.by_hand && due.generation == generation;
        refused == Some(generation.to_string()) && !self.due().await.is_some_and(asked_for)
    }

    /// Chooses when `wanted` is downloaded, once.
    pub(super) async fn plan(&self, wanted: &Wanted) -> Result<(), Trouble> {
        let generation = wanted.listed.generation;
        let spread = match wanted.kind {
            Kind::Full => FULL_SPREAD,
            Kind::Additions => ADDITIONS_SPREAD,
        };
        let latest = now() + spread.as_secs() as i64;
        let is_planned = |due: Due| due.generation == generation && due.at <= latest;
        if self.due().await.is_some_and(is_planned) {
            return Ok(());
        }
        let at = now() + up_to(spread).as_secs() as i64;
        self.set_due(Due {
            generation,
            at,
            by_hand: false,
        })
        .await
    }

    pub(super) async fn plan_now(&self, wanted: &Wanted) -> Result<(), Trouble> {
        self.set_due(Due {
            generation: wanted.listed.generation,
            at: now(),
            by_hand: true,
        })
        .await
    }

    async fn set_due(&self, due: Due) -> Result<(), Trouble> {
        let due = serde_json::to_string(&due).expect("a date is plain data");
        AppConfig::set_in(&self.db, keys::CATALOG_DUE, &due)
            .await
            .map_err(Trouble::Database)
    }

    /// What to save once `installed` is there: the additions that go with it come right after it,
    /// also when the server ends in between.
    pub(super) async fn due_after(&self, installed: &Snapshot) -> Option<String> {
        let due = (self.due().await).filter(|due| due.generation == installed.generation())?;
        let additions = self.last_seen()?.manifest.additions?;
        let fits = additions.base == installed.generation()
            && installed.additions.is_none()
            && !self.withdrawn().contains(&additions.generation);
        let next = Due {
            generation: additions.generation,
            at: now(),
            by_hand: due.by_hand,
        };
        fits.then(|| serde_json::to_string(&next).expect("a date is plain data"))
    }

    async fn due(&self) -> Option<Due> {
        let saved = self.setting(keys::CATALOG_DUE).await.ok().flatten()?;
        serde_json::from_str(&saved).ok()
    }

    /// Unix seconds at which the offered catalog is installed, unless nobody wants that.
    pub(super) async fn starts_at(&self) -> Option<i64> {
        let offered = lock(&self.offered).clone()?;
        let offered = self.news(&offered).first()?.listed.generation;
        let due = (self.due().await).filter(|due| due.generation == offered)?;
        let is_on =
            (due.by_hand || self.updates_itself().await.unwrap_or(false)) && self.is_wanted().await;
        (is_on && !self.is_refused(offered).await).then_some(due.at)
    }

    pub(super) fn retry_after(&self, trouble: &Trouble) {
        let mut retries = lock(&self.retries);
        if trouble.may_pass() {
            retries.next = Some(Instant::now() + until_retry(retries.failed));
            retries.failed += 1;
        } else {
            *retries = Retries::default();
        }
        drop(retries);
        self.replanned.notify_one();
    }

    /// Takes up a failure that was told before the restart.
    pub(super) fn retry_after_restart(&self, advice: RetryAdvice) {
        if advice == RetryAdvice::SameSourceLater {
            *lock(&self.retries) = Retries {
                failed: 1,
                next: Some(Instant::now() + until_retry(0)),
            };
        }
    }
}

fn now() -> i64 {
    chrono::Utc::now().timestamp()
}

fn up_to(longest: Duration) -> Duration {
    rand::rng().random_range(Duration::ZERO..longest)
}

/// After `failed` attempts that failed before this one: within the hour, then less often.
fn until_retry(failed: u32) -> Duration {
    let longest = FIRST_RETRY.saturating_mul(1 << failed.min(5)).min(DAY);
    longest / 2 + up_to(longest / 2)
}

/// Unix seconds in, without the jitter. A last check in the future was made with a wrong clock.
fn until_next_check(checked_at: Option<i64>, now: i64) -> Duration {
    let since = checked_at.and_then(|at| u64::try_from(now - at).ok());
    since.map_or(Duration::ZERO, |since| {
        DAY.saturating_sub(Duration::from_secs(since))
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    const HOUR: Duration = Duration::from_secs(3600);

    #[test]
    fn a_check_is_due_a_day_after_the_last_one() {
        let now = 1_800_000_000;
        assert_eq!(until_next_check(None, now), Duration::ZERO);
        assert_eq!(until_next_check(Some(now - 3600), now), 23 * HOUR);
        assert_eq!(until_next_check(Some(now - 90_000), now), Duration::ZERO);
        assert_eq!(
            until_next_check(Some(now + 90_000), now),
            Duration::ZERO,
            "the clock was wrong, and a server that restarts every night would never check"
        );
    }

    #[test]
    fn a_failed_attempt_is_repeated_within_the_hour_and_then_less_often() {
        for (failed, longest) in [(0, 1), (1, 2), (2, 4), (3, 8), (4, 16), (5, 24), (99, 24)] {
            for _ in 0..50 {
                let wait = until_retry(failed);
                assert!(
                    wait >= longest * HOUR / 2 && wait <= longest * HOUR,
                    "{failed}: {wait:?}"
                );
            }
        }
    }
}
