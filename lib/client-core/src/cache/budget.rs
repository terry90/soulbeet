use super::*;
use std::sync::Weak;
use tokio::sync::OwnedMutexGuard;

#[derive(Default)]
pub(super) struct AudioTransfers {
    tracks: StdMutex<HashMap<String, Weak<TokioMutex<()>>>>,
    pub(super) shared: TokioMutex<()>,
}

impl AudioTransfers {
    pub(super) async fn lock_track(&self, id: &str) -> (OwnedMutexGuard<()>, bool) {
        let (gate, waiting) = {
            let mut tracks = self.tracks.lock().unwrap_or_else(|e| e.into_inner());
            tracks.retain(|_, gate| gate.strong_count() > 0);
            if let Some(gate) = tracks.get(id).and_then(Weak::upgrade) {
                (gate, true)
            } else {
                let gate = Arc::new(TokioMutex::new(()));
                tracks.insert(id.to_owned(), Arc::downgrade(&gate));
                (gate, false)
            }
        };
        (gate.lock_owned().await, waiting)
    }
}

/// Increases happen under cache_lock. A cancelled transfer frees its reservation
/// after the part file guard removes the unfinished audio.
pub(super) struct AudioReservation<'a> {
    cache: &'a CacheManager,
    track: &'a str,
    pinned: bool,
    copies: u64,
    reserved: u64,
}

impl Drop for AudioReservation<'_> {
    fn drop(&mut self) {
        self.cache
            .reserved_audio_bytes
            .fetch_sub(self.reserved, Ordering::Relaxed);
    }
}

impl<'a> AudioReservation<'a> {
    pub(super) fn new(cache: &'a CacheManager, track: &'a str, pinned: bool, shared: bool) -> Self {
        Self {
            cache,
            track,
            pinned,
            // Shared storage copies the complete private staging file before removing it.
            copies: if shared { 2 } else { 1 },
            reserved: 0,
        }
    }

    pub(super) async fn check_before_request(&self) -> CoreResult<()> {
        let _guard = self.cache.cache_lock.lock().await;
        self.cache
            .space_for_locked(self.track, self.pinned, self.copies, true)
            .await?;
        Ok(())
    }

    pub(super) async fn reserve(&mut self, size: u64, chunked: bool) -> CoreResult<()> {
        let required = size
            .checked_mul(self.copies)
            .ok_or(CoreError::AudioStorageFull)?;
        if required <= self.reserved {
            return Ok(());
        }
        let _guard = self.cache.cache_lock.lock().await;
        let needed = required - self.reserved;
        let spare = self
            .cache
            .space_for_locked(self.track, self.pinned, needed, false)
            .await?;
        // Amortize checks for chunked responses using only already free space.
        let extra = if chunked {
            (spare / 16).min(256 * 1024)
        } else {
            0
        };
        self.cache
            .reserved_audio_bytes
            .fetch_add(needed + extra, Ordering::Relaxed);
        self.reserved += needed + extra;
        Ok(())
    }
}

enum Trim<'a> {
    Budget,
    SetLimit,
    Temporary,
    Download {
        track: &'a str,
        pinned: bool,
        probe: bool,
    },
}

#[derive(sqlx::FromRow)]
struct CachedAudio {
    track_id: String,
    local_path: String,
    size_bytes: i64,
    pinned: bool,
    pin_source: Option<String>,
}

impl CacheManager {
    pub(crate) fn audio_evictions(&self) -> u64 {
        self.audio_evictions.load(Ordering::Relaxed)
    }

    async fn committed_audio_bytes(&self) -> CoreResult<u64> {
        let bytes = sqlx::query_scalar::<_, i64>(
            "SELECT COALESCE(SUM(size_bytes), 0) FROM offline_downloads",
        )
        .fetch_one(&self.pool)
        .await?;
        Ok((bytes.max(0) as u64).saturating_add(self.retained_audio_bytes(true).await?))
    }

    // Sync, removal and replacement can all lose access after updating SQLite.
    // Forget a detached copy only when the provider confirms it no longer exists.
    pub(super) async fn retained_audio_bytes(&self, prune: bool) -> CoreResult<u64> {
        let rows: Vec<(String, i64)> = sqlx::query_as(
            "SELECT local_path, size_bytes FROM retained_audio
             WHERE local_path NOT IN (SELECT local_path FROM offline_downloads)",
        )
        .fetch_all(&self.pool)
        .await?;
        let states = self.audio_storage.inspect(rows.clone()).await?;
        let mut missing = Vec::new();
        let mut total = 0u64;
        for ((path, bytes), state) in rows.into_iter().zip(states) {
            if state == Availability::Missing {
                missing.push(path);
            } else {
                total = total.saturating_add(bytes.max(0) as u64);
            }
        }
        if prune && !missing.is_empty() {
            sqlx::query(
                "DELETE FROM retained_audio WHERE local_path IN (SELECT value FROM json_each(?))",
            )
            .bind(serde_json::to_string(&missing)?)
            .execute(&self.pool)
            .await?;
        }
        Ok(total)
    }

    pub(super) fn owns_audio_path(&self, path: &str) -> bool {
        is_document(path) || Path::new(path).parent() == Some(self.cache_dir.as_path())
    }

    pub(super) async fn forget_removed_audio(
        &self,
        track_id: &str,
        path: &str,
    ) -> CoreResult<bool> {
        let mut tx = self.pool.begin().await?;
        let removed =
            sqlx::query("DELETE FROM offline_downloads WHERE track_id = ? AND local_path = ?")
                .bind(track_id)
                .bind(path)
                .execute(&mut *tx)
                .await?;
        sqlx::query("DELETE FROM retained_audio WHERE local_path = ?")
            .bind(path)
            .execute(&mut *tx)
            .await?;
        tx.commit().await?;
        Ok(removed.rows_affected() > 0)
    }

    pub(super) async fn discard_unregistered_copy(&self, path: &str, bytes: u64) -> CoreResult<()> {
        if !self.audio_storage.remove(path).await {
            sqlx::query(
                "INSERT OR REPLACE INTO retained_audio (local_path, size_bytes) VALUES (?, ?)",
            )
            .bind(path)
            .bind(i64::try_from(bytes).unwrap_or(i64::MAX))
            .execute(&self.pool)
            .await?;
        }
        Ok(())
    }

    pub async fn enforce_budget(&self) -> CoreResult<usize> {
        let _guard = self.cache_lock.lock().await;
        self.enforce_budget_locked().await
    }

    pub(super) async fn enforce_budget_locked(&self) -> CoreResult<usize> {
        let limit = self.policy.read().await.max_bytes;
        let (evicted, _) = self.trim_audio_locked(limit, Trim::Budget).await?;
        Ok(evicted)
    }

    /// Clearing temporary music keeps both manual and automatic downloads.
    pub async fn clear_unpinned_cache(&self) -> CoreResult<usize> {
        let _guard = self.cache_lock.lock().await;
        self.sweep_orphaned_parts().await;
        let (evicted, _) = self.trim_audio_locked(0, Trim::Temporary).await?;
        self.note_kept_downloads_locked(|kept| kept.retry_failed()).await?;
        Ok(evicted)
    }

    pub(super) async fn apply_limit_locked(&self, limit: u64) -> CoreResult<()> {
        let target = limit
            .checked_sub(self.reserved_audio_bytes.load(Ordering::Relaxed))
            .ok_or(CoreError::AudioStorageFull)?;
        self.trim_audio_locked(target, Trim::SetLimit).await?;
        Ok(())
    }

    pub(super) async fn space_for_locked(
        &self,
        track: &str,
        pinned: bool,
        bytes: u64,
        probe: bool,
    ) -> CoreResult<u64> {
        let limit = self.policy.read().await.max_bytes;
        let target = limit
            .checked_sub(self.reserved_audio_bytes.load(Ordering::Relaxed))
            .and_then(|free| free.checked_sub(bytes))
            .ok_or(CoreError::AudioStorageFull)?;
        let (_, remaining) = self
            .trim_audio_locked(
                target,
                Trim::Download {
                    track,
                    pinned,
                    probe,
                },
            )
            .await?;
        Ok(target.saturating_sub(remaining))
    }

    /// Only a manual save or a lower limit can displace an automatic download.
    /// Automatic batches must not keep replacing their own earlier songs.
    async fn trim_audio_locked(&self, target: u64, reason: Trim<'_>) -> CoreResult<(usize, u64)> {
        let mut total = self.committed_audio_bytes().await?;
        if total <= target {
            return Ok((0, total));
        }

        let origins = self.pin_origins_locked().await?;
        let strict = matches!(reason, Trim::SetLimit | Trim::Download { .. });
        let (protected, allow_auto, probe) = match reason {
            Trim::Temporary => (None, false, false),
            Trim::Budget | Trim::SetLimit => (None, true, false),
            Trim::Download {
                track,
                pinned,
                probe,
            } => (
                Some(track),
                pinned || origins.get(track) == Some(&true),
                probe,
            ),
        };
        let rows = sqlx::query_as::<_, CachedAudio>(
            "SELECT track_id, local_path, size_bytes, pinned, pin_source FROM offline_downloads
             ORDER BY pinned, last_accessed_at, downloaded_at, track_id",
        )
        .fetch_all(&self.pool)
        .await?;
        let files = rows
            .iter()
            .map(|r| (r.local_path.clone(), r.size_bytes))
            .collect();
        let states = self.audio_storage.inspect(files).await?;
        let mut candidates: Vec<_> = rows
            .into_iter()
            .zip(states)
            .filter(|(row, state)| {
                if *state == Availability::Missing {
                    return true;
                }
                if *state == Availability::Inaccessible
                    || protected == Some(row.track_id.as_str())
                    || !self.owns_audio_path(&row.local_path)
                {
                    return false;
                }
                match origins.get(&row.track_id) {
                    Some(true) => false,
                    Some(false) => allow_auto,
                    // A favorite can be removed before the next automatic sync.
                    None => {
                        !row.pinned
                            || row.pin_source.as_deref().is_some_and(|source| {
                                matches!(source, "starred" | "drive_mix" | "weekly_radar")
                                    || source.starts_with("seasonal:")
                            })
                    }
                }
            })
            .collect();
        candidates.sort_by_key(|(_, state)| *state != Availability::Missing);

        // A failed admission must not discard playable songs for an impossible save.
        if strict {
            let reclaimable = candidates
                .iter()
                .map(|(r, _)| r.size_bytes as u64)
                .sum::<u64>();
            if reclaimable < total - target {
                return Err(CoreError::AudioStorageFull);
            }
            if probe {
                return Ok((0, total));
            }
        }

        let mut evicted = 0;
        for (row, state) in candidates {
            if total <= target {
                break;
            }
            // Never hold a SQLite transaction across a document provider call.
            if state != Availability::Missing && !self.audio_storage.remove(&row.local_path).await {
                continue;
            }
            if self
                .forget_removed_audio(&row.track_id, &row.local_path)
                .await?
            {
                total = total.saturating_sub(row.size_bytes as u64);
                evicted += 1;
                self.audio_evictions.fetch_add(1, Ordering::Relaxed);
            }
        }
        if strict && total > target {
            return Err(CoreError::AudioStorageFull);
        }
        Ok((evicted, total))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::TempDir;

    #[tokio::test]
    async fn reservations_recheck_lower_limits_and_release_on_cancellation() {
        let temp = TempDir::new().unwrap();
        let cache = CacheManager::new(
            crate::db::open_pool(Path::new(":memory:")).await.unwrap(),
            crate::test_http_client(),
            temp.path().join("audio"),
            temp.path().join("art"),
            CachePolicy {
                max_bytes: 100,
                ..Default::default()
            },
            Arc::new(RwLock::new(None)),
        );
        let mut first = AudioReservation::new(&cache, "one", true, false);
        let mut second = AudioReservation::new(&cache, "two", false, false);
        first.reserve(50, false).await.unwrap();
        second.reserve(50, false).await.unwrap();
        assert!(matches!(
            first.reserve(51, false).await,
            Err(CoreError::AudioStorageFull)
        ));

        let mut policy = cache.policy().await;
        policy.max_bytes = 50;
        assert!(matches!(
            cache.set_policy(policy.clone()).await,
            Err(CoreError::AudioStorageFull)
        ));
        assert_eq!(cache.policy().await.max_bytes, 100);
        drop(first);
        cache.set_policy(policy).await.unwrap();
        assert!(matches!(
            second.reserve(51, false).await,
            Err(CoreError::AudioStorageFull)
        ));
        drop(second);
        assert_eq!(cache.reserved_audio_bytes.load(Ordering::Relaxed), 0);
    }
}
