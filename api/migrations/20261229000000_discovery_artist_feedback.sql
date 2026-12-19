ALTER TABLE discovery_rejections ADD COLUMN profile TEXT;
ALTER TABLE discovery_candidates ADD COLUMN artist_drop_factor REAL NOT NULL DEFAULT 1.0
    CHECK (artist_drop_factor > 0 AND artist_drop_factor <= 1);
