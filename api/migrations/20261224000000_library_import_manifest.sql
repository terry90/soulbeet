-- NULL denotes older rows. A single-file row already has an exact source path,
-- but an older directory row must be scanned again before it can change files.
ALTER TABLE library_import_items ADD COLUMN audio_files_json TEXT;
