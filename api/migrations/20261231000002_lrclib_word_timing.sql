ALTER TABLE user_settings ADD COLUMN lrclib_word_timing INTEGER NOT NULL DEFAULT 0
    CHECK (lrclib_word_timing IN (0, 1));
