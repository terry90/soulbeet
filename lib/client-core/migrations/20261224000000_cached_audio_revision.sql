-- A Navidrome song ID survives file upgrades. Keep ratings, tags, play counts
-- and the local sync timestamp out of the media revision.
CREATE VIEW track_audio_sources AS
SELECT id, lower(nullif(trim(suffix), '')) AS suffix, content_type, bit_rate, size_bytes,
       printf('%s/%s/%lld/%lld/%lld', lower(trim(suffix)), lower(trim(content_type)),
              size_bytes, bit_rate, duration_secs) AS revision
FROM tracks;

ALTER TABLE offline_downloads ADD COLUMN source_revision TEXT;

-- Older raw downloads were all labelled FLAC. Where the byte count matches
-- the original we can recover its format. A different length needs a refresh.
UPDATE offline_downloads AS d
SET source_revision = s.revision,
    format = CASE WHEN d.bit_rate IS NULL AND s.size_bytes = d.size_bytes
                  THEN coalesce(s.suffix, d.format) ELSE d.format END,
    bit_rate = CASE WHEN d.bit_rate IS NULL AND s.size_bytes = d.size_bytes
                    THEN s.bit_rate ELSE d.bit_rate END
FROM track_audio_sources AS s
WHERE s.id = d.track_id
  AND (d.bit_rate IS NOT NULL OR s.size_bytes = d.size_bytes);

-- Keep the previous file available offline until its replacement commits.
CREATE VIEW offline_download_status AS
SELECT d.*, d.source_revision IS s.revision AS is_current
FROM offline_downloads d LEFT JOIN track_audio_sources s ON s.id = d.track_id;
