CREATE TABLE IF NOT EXISTS track_sonic_neighbors (
    song_id TEXT NOT NULL,
    neighbor_song_id TEXT NOT NULL,
    similarity REAL NOT NULL,
    PRIMARY KEY (song_id, neighbor_song_id)
);
CREATE INDEX IF NOT EXISTS idx_sonic_neighbors_song
    ON track_sonic_neighbors(song_id, similarity DESC);
CREATE INDEX IF NOT EXISTS idx_sonic_neighbors_neighbor
    ON track_sonic_neighbors(neighbor_song_id);

CREATE TABLE IF NOT EXISTS track_sonic_meta (
    song_id TEXT PRIMARY KEY NOT NULL,
    bpm REAL,
    camelot_key TEXT,
    energy REAL
);
