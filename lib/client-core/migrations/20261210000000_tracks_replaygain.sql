ALTER TABLE tracks ADD COLUMN rg_track_gain REAL;
ALTER TABLE tracks ADD COLUMN rg_album_gain REAL;
ALTER TABLE tracks ADD COLUMN rg_track_peak REAL;
ALTER TABLE tracks ADD COLUMN rg_album_peak REAL;

-- Force one full sync on existing client mirrors so pre-existing tracks populate ReplayGain metadata.
DELETE FROM sync_cursor WHERE key = 'last_full_sync_unix';
