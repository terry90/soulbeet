-- Only unfinished annotation transfers survive the import worker and restart.
CREATE TABLE library_import_annotation_restores (
    user_id TEXT NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    destination TEXT NOT NULL,
    restore_json TEXT NOT NULL,
    PRIMARY KEY (user_id, destination)
);
