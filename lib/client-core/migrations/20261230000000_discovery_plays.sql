ALTER TABLE playback_session ADD COLUMN active_play_json TEXT;

-- A preview play is neither an edit to the track nor a reason to retain a deleted track.
CREATE TABLE pending_discovery_plays (
    seq INTEGER PRIMARY KEY AUTOINCREMENT,
    expected_server TEXT NOT NULL,
    expected_user_id TEXT NOT NULL,
    expected_session_id TEXT NOT NULL,
    play_id TEXT NOT NULL,
    song_id TEXT NOT NULL,
    discovery_track_id TEXT,
    started_at_ms INTEGER NOT NULL,
    generation INTEGER NOT NULL,
    attempts INTEGER NOT NULL DEFAULT 0,
    next_retry_at INTEGER NOT NULL DEFAULT 0,
    UNIQUE (expected_server, expected_user_id, expected_session_id, play_id)
);

CREATE INDEX idx_pending_discovery_plays_due ON pending_discovery_plays(next_retry_at, seq);
