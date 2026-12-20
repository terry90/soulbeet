-- A complete pending map can clear only tracks it has actually covered.
CREATE TABLE unchecked_discovery_tracks (
    seq INTEGER PRIMARY KEY AUTOINCREMENT,
    song_id TEXT NOT NULL UNIQUE REFERENCES tracks(id) ON DELETE CASCADE,
    verified_owner TEXT
);

CREATE TRIGGER tracks_require_discovery_check AFTER INSERT ON tracks
WHEN EXISTS (SELECT 1 FROM sync_cursor WHERE key = 'discovery_map')
BEGIN
    INSERT OR REPLACE INTO unchecked_discovery_tracks (song_id) VALUES (NEW.id);
END;
