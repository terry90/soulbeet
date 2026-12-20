-- Keep charging a replaced or removed copy until storage confirms it is gone.
CREATE TABLE retained_audio (
    local_path TEXT PRIMARY KEY NOT NULL,
    size_bytes INTEGER NOT NULL
);

CREATE TRIGGER retain_replaced_audio
AFTER UPDATE OF local_path ON offline_downloads
WHEN OLD.local_path <> NEW.local_path
BEGIN
    INSERT OR REPLACE INTO retained_audio VALUES (OLD.local_path, OLD.size_bytes);
END;

CREATE TRIGGER retain_removed_audio
AFTER DELETE ON offline_downloads
BEGIN
    INSERT OR REPLACE INTO retained_audio VALUES (OLD.local_path, OLD.size_bytes);
END;
