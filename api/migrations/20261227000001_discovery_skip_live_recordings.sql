ALTER TABLE user_settings ADD COLUMN discovery_skip_live_recordings INTEGER NOT NULL DEFAULT 0;

-- A saved pool may predate the preference or an in-flight generation may have
-- used the old choice. Discovery must draw only from a matching pool.
ALTER TABLE discovery_candidates ADD COLUMN skip_live_recordings INTEGER NOT NULL DEFAULT 0;
