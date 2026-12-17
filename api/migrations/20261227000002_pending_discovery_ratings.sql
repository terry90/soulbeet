-- A timed-out request may still commit after later writes, including retries
-- with the same rating. Count unresolved writes for each possible value (0
-- clears a rating). Like the marker, these follow the song across rescans.
CREATE TABLE pending_discovery_ratings (
    folder_id TEXT NOT NULL,
    song_id TEXT NOT NULL,
    rating INTEGER NOT NULL CHECK (rating BETWEEN 0 AND 5),
    outstanding INTEGER NOT NULL CHECK (outstanding > 0),
    PRIMARY KEY (folder_id, song_id, rating),
    FOREIGN KEY (folder_id, song_id) REFERENCES discovery_rating_origins(folder_id, song_id)
        ON DELETE CASCADE
);

-- Previously an unresolved write was the current rating during a write,
-- or the alternate after reconciliation. While unconfirmed, the alternate
-- is the last acknowledged value and must stay on the origin.
INSERT INTO pending_discovery_ratings (folder_id, song_id, rating, outstanding)
SELECT folder_id, song_id,
       CASE WHEN unconfirmed THEN COALESCE(rating, 0) ELSE alternate_rating END, 1
FROM discovery_rating_origins
WHERE unconfirmed OR alternate_rating IS NOT NULL;

UPDATE discovery_rating_origins SET alternate_rating = NULL
WHERE NOT unconfirmed AND alternate_rating IS NOT NULL;
