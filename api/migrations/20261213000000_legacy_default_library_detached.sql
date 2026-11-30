-- Tracks whether Soulbeet already detached Navidrome's default Library 1 from a user
-- once their legacy folders were migrated or dismissed, so manual re-attachment later
-- is respected and never undone by future library syncs.
ALTER TABLE legacy_folders ADD COLUMN default_library_detached_at TEXT;
