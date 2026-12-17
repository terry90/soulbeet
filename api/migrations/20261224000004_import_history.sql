-- Clearing history hides only the observed job revision. A retry becomes visible again.
ALTER TABLE jobs ADD COLUMN import_cleared_seq INTEGER;
