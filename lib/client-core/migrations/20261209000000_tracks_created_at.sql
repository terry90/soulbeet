-- Track library creation timestamp from Navidrome/OpenSubsonic so "Recently Added"
-- sorts by when tracks entered the library rather than local metadata sync/star timestamps.

ALTER TABLE tracks ADD COLUMN created_at TEXT;

CREATE INDEX IF NOT EXISTS idx_tracks_created_at ON tracks(created_at);
