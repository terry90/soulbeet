-- Allow 'enrich_in_place' as a library_import_batches.mode value.
-- Save and restore library_import_items explicitly inside sqlx's single atomic
-- migration transaction so ON DELETE CASCADE on batch_id never drops child rows
-- while rebuilding library_import_batches.

CREATE TEMP TABLE _saved_library_import_items AS
SELECT
    id, batch_id, seq, source_path, display_name, is_album_dir,
    file_count, status, skip_kind, failure_json, choices_json, updated_at
FROM library_import_items;

DROP TABLE library_import_items;

CREATE TABLE library_import_batches_new (
    id TEXT PRIMARY KEY NOT NULL,
    user_id TEXT NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    target_folder_id TEXT NOT NULL REFERENCES folders(id) ON DELETE CASCADE,
    target_path TEXT NOT NULL,
    source_path TEXT NOT NULL,
    mode TEXT NOT NULL CHECK (mode IN ('tag_and_organize', 'tag_in_place', 'register_as_is', 'enrich_in_place')),
    status TEXT NOT NULL CHECK (status IN ('queued', 'running', 'paused', 'completed', 'cancelled', 'failed')),
    total_units INTEGER NOT NULL DEFAULT 0,
    total_files INTEGER NOT NULL DEFAULT 0,
    completed_units INTEGER NOT NULL DEFAULT 0,
    imported_units INTEGER NOT NULL DEFAULT 0,
    needs_decision_units INTEGER NOT NULL DEFAULT 0,
    skipped_units INTEGER NOT NULL DEFAULT 0,
    failed_units INTEGER NOT NULL DEFAULT 0,
    already_indexed_files INTEGER NOT NULL DEFAULT 0,
    origin TEXT NOT NULL CHECK (origin IN ('ui', 'mcp')),
    error TEXT,
    created_at TEXT NOT NULL DEFAULT (datetime('now')),
    updated_at TEXT NOT NULL DEFAULT (datetime('now')),
    finished_at TEXT
);

INSERT INTO library_import_batches_new (
    id, user_id, target_folder_id, target_path, source_path, mode, status,
    total_units, total_files, completed_units, imported_units,
    needs_decision_units, skipped_units, failed_units, already_indexed_files,
    origin, error, created_at, updated_at, finished_at
)
SELECT
    id, user_id, target_folder_id, target_path, source_path, mode, status,
    total_units, total_files, completed_units, imported_units,
    needs_decision_units, skipped_units, failed_units, already_indexed_files,
    origin, error, created_at, updated_at, finished_at
FROM library_import_batches;

DROP TABLE library_import_batches;
ALTER TABLE library_import_batches_new RENAME TO library_import_batches;

CREATE INDEX IF NOT EXISTS idx_lib_import_batches_user
    ON library_import_batches(user_id, created_at DESC);

CREATE TABLE library_import_items (
    id TEXT PRIMARY KEY NOT NULL,
    batch_id TEXT NOT NULL REFERENCES library_import_batches(id) ON DELETE CASCADE,
    seq INTEGER NOT NULL,
    source_path TEXT NOT NULL,
    display_name TEXT NOT NULL,
    is_album_dir INTEGER NOT NULL DEFAULT 0,
    file_count INTEGER NOT NULL DEFAULT 1,
    status TEXT NOT NULL CHECK (status IN ('pending', 'importing', 'imported', 'needs_decision', 'skipped_duplicate', 'failed', 'dismissed')),
    skip_kind TEXT,
    failure_json TEXT,
    choices_json TEXT,
    updated_at TEXT NOT NULL DEFAULT (datetime('now'))
);

INSERT INTO library_import_items (
    id, batch_id, seq, source_path, display_name, is_album_dir,
    file_count, status, skip_kind, failure_json, choices_json, updated_at
)
SELECT
    id, batch_id, seq, source_path, display_name, is_album_dir,
    file_count, status, skip_kind, failure_json, choices_json, updated_at
FROM _saved_library_import_items;

DROP TABLE _saved_library_import_items;

CREATE INDEX IF NOT EXISTS idx_lib_import_items_batch_status
    ON library_import_items(batch_id, status, seq);
