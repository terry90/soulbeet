ALTER TABLE discovery_tracks ADD COLUMN promoted_path TEXT;

CREATE TABLE preview_play_receipts (
    user_id TEXT NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    play_id TEXT NOT NULL,
    payload_digest BLOB NOT NULL,
    generation INTEGER NOT NULL,
    claimed_at_ms INTEGER NOT NULL,
    outcome TEXT NOT NULL CHECK (outcome IN ('claimed', 'forwarded', 'uncertain')),
    PRIMARY KEY (user_id, play_id)
);

CREATE INDEX idx_preview_play_receipts_claimed ON preview_play_receipts(claimed_at_ms);
