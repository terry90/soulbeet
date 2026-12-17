-- Navidrome annotations belong to the listener and song, even while a scan
-- temporarily hides the song or corrects a stale discovery_tracks.song_id.
-- Keep the marker available across that gap. During a write, alternate_rating
-- is the last acknowledged value. After a timeout it can be a delayed write.
CREATE TABLE discovery_rating_origins (
    folder_id TEXT NOT NULL REFERENCES folders(id) ON DELETE CASCADE,
    song_id TEXT NOT NULL,
    rating INTEGER,
    unconfirmed INTEGER NOT NULL,
    alternate_rating INTEGER,
    PRIMARY KEY (folder_id, song_id)
);

INSERT INTO discovery_rating_origins (folder_id, song_id, rating, unconfirmed)
SELECT folder_id, song_id, rating, rating_unconfirmed
FROM discovery_tracks
WHERE status = 'Pending' AND song_id IS NOT NULL AND song_id != ''
  AND (rating IS NOT NULL OR rating_unconfirmed = 1)
GROUP BY folder_id, song_id
HAVING COUNT(*) = 1;
