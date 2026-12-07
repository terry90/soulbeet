CREATE TABLE IF NOT EXISTS dropped_song_tombstones (
    song_id TEXT PRIMARY KEY NOT NULL,
    dropped_at INTEGER NOT NULL
);
