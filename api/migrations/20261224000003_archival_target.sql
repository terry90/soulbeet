-- Keep the acquisition identity across downloads, restarts and Navidrome ID changes.
ALTER TABLE archival_upgrade_jobs ADD COLUMN fast_acquisition_id TEXT
    REFERENCES fast_acquisitions(id) ON DELETE SET NULL;

-- Only an unambiguous original song can identify an existing pending upgrade.
UPDATE archival_upgrade_jobs AS job
SET fast_acquisition_id = (
    SELECT min(f.id) FROM fast_acquisitions AS f
    WHERE f.user_id = job.user_id AND f.folder_id = job.folder_id
      AND f.navidrome_song_id = job.navidrome_song_id
    HAVING count(*) = 1
)
WHERE status IN ('queued', 'searching', 'downloading')
  AND nullif(navidrome_song_id, '') IS NOT NULL;

-- The existing active_song_unique index protects jobs with a song ID.
DROP INDEX idx_archival_upgrades_active_unique;
CREATE UNIQUE INDEX idx_archival_upgrades_active_unique
    ON archival_upgrade_jobs(user_id, lower(artist), lower(title))
    WHERE status IN ('queued', 'searching', 'downloading')
      AND nullif(navidrome_song_id, '') IS NULL;
