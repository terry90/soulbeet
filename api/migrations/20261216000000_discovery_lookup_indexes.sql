CREATE INDEX IF NOT EXISTS idx_discovery_tracks_path
    ON discovery_tracks(path);

CREATE INDEX IF NOT EXISTS idx_discovery_candidates_lookup
    ON discovery_candidates(user_id, profile, used, score DESC);
