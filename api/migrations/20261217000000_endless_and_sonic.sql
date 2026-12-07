-- Endless continuation settings per user and sonic audio feature cache per library file.

ALTER TABLE user_settings ADD COLUMN endless_enabled INTEGER NOT NULL DEFAULT 1;
ALTER TABLE user_settings ADD COLUMN endless_feel TEXT NOT NULL DEFAULT 'balanced'
    CHECK (endless_feel IN ('tight', 'balanced', 'adventurous'));
ALTER TABLE user_settings ADD COLUMN endless_batch_size INTEGER NOT NULL DEFAULT 5;
ALTER TABLE user_settings ADD COLUMN endless_trigger_remaining INTEGER NOT NULL DEFAULT 2;
ALTER TABLE user_settings ADD COLUMN endless_include_discovery INTEGER NOT NULL DEFAULT 0;

CREATE TABLE IF NOT EXISTS track_audio_features (
    file_key TEXT PRIMARY KEY NOT NULL,
    song_id TEXT NOT NULL,
    file_size INTEGER NOT NULL,
    file_mtime INTEGER NOT NULL,
    analyzer_version INTEGER NOT NULL,
    bpm REAL,
    camelot_key TEXT,
    energy REAL,
    embedding_dim INTEGER NOT NULL DEFAULT 0,
    embedding_f16 BLOB NOT NULL DEFAULT X'',
    error TEXT,
    analyzed_at TEXT NOT NULL DEFAULT (datetime('now'))
);

CREATE INDEX IF NOT EXISTS idx_track_audio_features_song_id ON track_audio_features(song_id);
CREATE INDEX IF NOT EXISTS idx_track_audio_features_version ON track_audio_features(analyzer_version);
