-- A deleted mix can have staged songs from different annual cycles.
-- Older rows still use the saved playlist deadline until their mix is deleted.
ALTER TABLE discovery_tracks ADD COLUMN retired_mix_expires_at TEXT;
