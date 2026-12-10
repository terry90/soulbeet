ALTER TABLE playlists ADD COLUMN offline_priority INTEGER NOT NULL DEFAULT 0;

UPDATE playlists
SET offline_priority = 1
WHERE LOWER(COALESCE(comment, '')) LIKE '%offline_priority%'
   OR TRIM(LOWER(COALESCE(slug, ''))) IN ('drive', 'drive_mix', 'drive-mix');
