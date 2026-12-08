-- User preference for automatic background archival FLAC upgrades of lossy tracks.
-- Defaults to 'kept_only' to preserve existing On-Keep/Star/Promote behavior.
ALTER TABLE user_settings ADD COLUMN archival_upgrade_mode TEXT NOT NULL DEFAULT 'kept_only'
    CHECK (archival_upgrade_mode IN ('off', 'kept_only', 'all_lossy'));

-- Prevent concurrent duplicate active upgrades for the same Navidrome song ID even when
-- different callers supply slightly different artist/title spellings.
CREATE UNIQUE INDEX IF NOT EXISTS idx_archival_upgrades_active_song_unique
    ON archival_upgrade_jobs(user_id, navidrome_song_id)
    WHERE navidrome_song_id IS NOT NULL
      AND navidrome_song_id != ''
      AND status IN ('queued', 'searching', 'downloading');

-- Speed up post-index checks that exclude archival upgrades' own ledger jobs.
CREATE INDEX IF NOT EXISTS idx_archival_upgrades_job_id
    ON archival_upgrade_jobs(job_id)
    WHERE job_id IS NOT NULL;
