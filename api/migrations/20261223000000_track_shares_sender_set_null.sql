-- Preserve recipient track share provenance when the sender account is deleted.
-- Rebuild track_shares so sender_user_id is nullable with ON DELETE SET NULL,
-- while recipient_user_id keeps ON DELETE CASCADE.

CREATE TABLE track_shares_new (
    id TEXT PRIMARY KEY NOT NULL,
    batch_id TEXT NOT NULL,
    sender_user_id TEXT REFERENCES users(id) ON DELETE SET NULL,
    recipient_user_id TEXT NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    source_song_id TEXT NOT NULL,
    target_song_id TEXT,
    source_path TEXT NOT NULL,
    target_path TEXT NOT NULL,
    artist TEXT NOT NULL,
    album TEXT NOT NULL,
    title TEXT NOT NULL,
    link_mode TEXT NOT NULL CHECK (link_mode IN ('hardlink', 'reflink', 'copy')),
    origin TEXT NOT NULL CHECK (origin IN ('ui', 'mcp', 'migration')),
    created_at TEXT NOT NULL DEFAULT (datetime('now'))
);

INSERT INTO track_shares_new (
    id, batch_id, sender_user_id, recipient_user_id,
    source_song_id, target_song_id, source_path, target_path,
    artist, album, title, link_mode, origin, created_at
)
SELECT
    id, batch_id, sender_user_id, recipient_user_id,
    source_song_id, target_song_id, source_path, target_path,
    artist, album, title, link_mode, origin, created_at
FROM track_shares;

DROP TABLE track_shares;
ALTER TABLE track_shares_new RENAME TO track_shares;

CREATE INDEX idx_track_shares_sender ON track_shares(sender_user_id, created_at DESC);
CREATE INDEX idx_track_shares_recipient ON track_shares(recipient_user_id, created_at DESC);
CREATE INDEX idx_track_shares_batch ON track_shares(batch_id);
