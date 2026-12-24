ALTER TABLE tracks ADD COLUMN starred_at INTEGER;
CREATE INDEX IF NOT EXISTS idx_tracks_starred_at ON tracks(starred, starred_at DESC, updated_at DESC);
