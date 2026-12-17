-- Only a new manual save may replace documents the user could not access at
-- that moment. A later mount or permission loss must not duplicate a library.
ALTER TABLE offline_pins ADD COLUMN recovery_paths_json TEXT NOT NULL DEFAULT '{}';
